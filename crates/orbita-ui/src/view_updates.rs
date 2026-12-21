//! Validated updates and wakeups exchanged with a single SDK window.
use alloc::{string::String, vec::Vec};

/// Maximum OP01 packet including the magic, lengths and 32 UTF-8 pairs.
pub const PATCH_LIMIT: usize = 4 + 32 * (8 + 48 + 256);

/// Stable label slots, populated once when the SDK publishes a design.
#[derive(Default)]
pub struct Labels(Vec<(String, Option<String>)>);

fn field<'a>(rest: &mut &'a [u8], limit: usize) -> Option<&'a str> {
    let len = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    if len > limit {
        return None;
    }
    let (value, tail) = rest[4..].split_at_checked(len)?;
    *rest = tail;
    core::str::from_utf8(value).ok()
}

impl Labels {
    /// Build slots for the validated label identifiers of an OV01 view.
    pub fn new<'a>(ids: impl Iterator<Item = &'a str>) -> Self {
        Self(ids.map(|id| (String::from(id), None)).collect())
    }

    /// Queue a single legacy VIEW_TEXT update. Subsequent writes replace it.
    pub fn set(&mut self, id: &str, value: &str) -> bool {
        let Some((_, item)) = self.0.iter_mut().find(|(name, _)| name == id) else {
            return false;
        };
        if value.len() > 256 {
            return false;
        }
        *item = Some(value.into());
        true
    }

    /// Accept only complete, nonempty OP01 updates. On error leave every
    /// pending slot unchanged, including changes queued before this packet.
    pub fn apply(&mut self, bytes: &[u8]) -> Option<()> {
        if bytes.len() > PATCH_LIMIT {
            return None;
        }
        let mut rest = bytes.strip_prefix(b"OP01")?;
        let mut changes = Vec::new();
        let mut mask = 0u32;
        while !rest.is_empty() {
            let id = field(&mut rest, 48)?;
            let text = field(&mut rest, 256)?;
            let i = self.0.iter().position(|(name, _)| name == id)?;
            let bit = 1u32.checked_shl(i as u32)?;
            if mask & bit != 0 {
                return None;
            }
            mask |= bit;
            changes.push((i, text));
        }
        if mask == 0 {
            return None;
        }
        for (index, text) in changes {
            self.0[index].1 = Some(text.into());
        }
        Some(())
    }

    /// Take the most recent update to each affected label exactly once.
    pub fn drain(&mut self) -> impl Iterator<Item = (&str, String)> {
        self.0
            .iter_mut()
            .filter_map(|(id, value)| Some((id.as_str(), value.take()?)))
    }
}

/// Event mailbox for a parked view syscall. An action beats a simultaneous
/// timeout. A closed window stays closed until a new view is mounted.
#[derive(Default)]
pub struct Mailbox {
    event: Option<u64>,
    deadline: Option<u64>,
    queued_input: Option<f64>,
    delivered_input: Option<f64>,
}

impl Mailbox {
    /// Record a wait in monotonic milliseconds. Zero means no deadline.
    pub fn wait(&mut self, now: u64, timeout: u64) {
        self.delivered_input = None;
        self.deadline = (timeout != 0).then(|| now.saturating_add(timeout));
    }

    /// Wake the process for a pending signal even during an indefinite wait.
    /// A zero process deadline means the alarm is disarmed.
    pub fn limit_by_alarm(&mut self, deadline: u64) {
        if deadline != 0 {
            self.deadline = Some(self.deadline.map_or(deadline, |d| d.min(deadline)));
        }
    }

    /// A closed view needs a new window ID on its next VIEW_SHOW.
    pub fn closed(&self) -> bool {
        self.event == Some(u64::MAX)
    }

    /// Read one action if the mailbox has space, or make close terminal.
    pub fn poll(&mut self, open: bool, action: impl FnOnce() -> Option<u64>) {
        self.poll_timed(open, None, action);
    }

    /// Retain the original desktop input stamp across an asynchronous
    /// trip through ring 3. A second action can already be queued while
    /// the first is still being handled.
    pub fn poll_timed(&mut self, open: bool, input: Option<f64>, action: impl FnOnce() -> Option<u64>) {
        if !open {
            self.event = Some(u64::MAX);
            self.queued_input = None;
            self.delivered_input = None;
        } else if self.event.is_none() {
            self.event = action();
            self.queued_input = self.event.and(input);
        }
    }

    /// Attribute the first visible response to the delivered action once.
    pub fn response_time(&mut self) -> Option<f64> {
        self.delivered_input.take()
    }

    /// Whether a parked request has a result.
    pub fn ready(&self, now: u64) -> bool {
        self.event.is_some() || self.deadline.is_some_and(|deadline| now >= deadline)
    }

    /// Return a syscall result, consuming an action or expired timeout.
    pub fn take(&mut self, now: u64) -> Option<u64> {
        if !self.ready(now) {
            return None;
        }
        self.deadline = None;
        if self.closed() {
            return self.event;
        }
        self.delivered_input = self.queued_input.take();
        Some(self.event.take().unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn packet(fields: &[&str]) -> Vec<u8> {
        let mut buf = Vec::from(*b"OP01");
        for field in fields {
            buf.extend_from_slice(&(field.len() as u32).to_le_bytes());
            buf.extend_from_slice(field.as_bytes());
        }
        buf
    }

    #[test]
    fn response_follows_delivery_even_with_another_click_queued() {
        let mut b = Mailbox::default();
        b.poll_timed(true, Some(0.01), || Some(2));
        assert_eq!(b.response_time(), None);
        assert_eq!(b.take(20), Some(2));
        b.poll_timed(true, Some(0.03), || Some(3));
        assert_eq!(b.response_time(), Some(0.01));
        assert_eq!(b.response_time(), None);
        assert_eq!(b.take(40), Some(3));
        assert_eq!(b.response_time(), Some(0.03));
        b.wait(45, 5);
        assert_eq!(b.take(50), Some(0));
        assert_eq!(b.response_time(), None);
        b.poll_timed(true, Some(0.06), || Some(4));
        assert_eq!(b.take(62), Some(4));
        b.poll(false, || None);
        assert_eq!(b.response_time(), None);
    }

    #[test]
    fn patch_is_atomic_and_coalesces_legacy_updates() {
        let mut labels = Labels::new(["a", "b"].into_iter());
        assert!(labels.set("a", "old"));
        assert!(!labels.set("missing", "bad"));
        for bad in [
            packet(&[]),
            packet(&["a", "bad", "missing", "?"]),
            packet(&["a", "bad", "a", "?"]),
            packet(&["a", "bad", "b"]),
            packet(&["a", &"a".repeat(257)]),
        ] {
            assert!(labels.apply(&bad).is_none());
        }
        assert_eq!(
            labels.drain().collect::<Vec<_>>(),
            vec![("a", "old".into())]
        );
        labels.apply(&packet(&["b", "новое", "a", ""])).unwrap();
        labels.apply(&packet(&["a", "42"])).unwrap();
        assert_eq!(
            labels.drain().collect::<Vec<_>>(),
            vec![("a", "42".into()), ("b", "новое".into())]
        );
        assert_eq!(labels.drain().count(), 0);
    }

    #[test]
    fn malformed_single_update_never_writes() {
        let mut labels = Labels::new(["a"].into_iter());
        let mut bytes = packet(&["a", "я"]);
        for n in 0..bytes.len() {
            assert!(labels.apply(&bytes[..n]).is_none());
        }
        *bytes.last_mut().unwrap() = 0xff;
        assert!(labels.apply(&bytes).is_none());
        assert_eq!(labels.drain().count(), 0);
    }

    #[test]
    fn process_alarm_bounds_wait_and_remount_clears_close() {
        let mut inbox = Mailbox::default();
        inbox.wait(5, 0);
        inbox.limit_by_alarm(0);
        assert!(!inbox.ready(100));
        inbox.limit_by_alarm(110);
        assert_eq!(inbox.take(109), None);
        assert_eq!(inbox.take(110), Some(0));
        inbox.wait(120, 2);
        inbox.limit_by_alarm(130);
        assert_eq!(inbox.take(122), Some(0));
        inbox.poll(false, || None);
        assert_eq!(inbox.take(130), Some(u64::MAX));
        assert!(inbox.closed());
        inbox = Mailbox::default();
        assert!(!inbox.closed());
    }

    #[test]
    fn parked_click_beats_deadline_and_close_beats_click() {
        let mut inbox = Mailbox::default();
        inbox.wait(10, 5);
        assert_eq!(inbox.take(14), None);
        inbox.poll(true, || Some(2));
        inbox.poll(true, || panic!("must not drop the next action"));
        assert_eq!(inbox.take(15), Some(2));
        assert_eq!(inbox.take(16), None);
        inbox.wait(16, 0);
        assert_eq!(inbox.take(200), None);
        inbox.poll(true, || Some(4));
        inbox.poll(false, || None);
        assert_eq!(inbox.take(200), Some(u64::MAX));
        assert_eq!(inbox.take(201), Some(u64::MAX));
    }

    #[test]
    fn timers_are_independent_and_fire_only_once() {
        let mut first = Mailbox::default();
        let mut second = Mailbox::default();
        first.wait(1, 1000);
        second.wait(200, 800);
        assert_eq!(second.take(1000), Some(0));
        assert_eq!(first.take(1000), None);
        assert_eq!(first.take(1001), Some(0));
        assert_eq!(second.take(1001), None);
    }
}
