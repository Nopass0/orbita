//! Validated updates and wakeups exchanged with a single SDK window.
mod clipboard;
mod typing;
pub use clipboard::{PasteError, WindowEvent};
use clipboard::Access;
use alloc::{string::String, sync::Arc, vec::Vec};
use crate::gfx::bitmap::BitmapWallpaper;

/// A decoded, window-local application icon. It has no file or program name
/// attached. A client cannot use the image to claim another package's actions.
#[derive(Clone)]
pub struct WindowIcon(pub(crate) crate::apps::icon_pack::Tile);

impl WindowIcon {
    /// Decode one bounded noninterlaced PNG with transparency. Inspect the
    /// header before allocating the output and reject malformed CRCs as well.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if !orbita_abi::nr::view_icon_valid(bytes.len() as u64, 0, 0)
            || bytes.get(8..16)? != b"\0\0\0\rIHDR"
        {
            return None;
        }
        for dim in bytes.get(16..24)?.chunks_exact(4) {
            if !(8..=512).contains(&u32::from_be_bytes(dim.try_into().ok()?)) {
                return None;
            }
        }
        let image = BitmapWallpaper::icon(bytes)?;
        let key = crate::gfx::bitmap::crc32(bytes) as usize;
        Some(Self((key, Arc::new(image))))
    }
}

#[test]
fn view_icons_are_bounded_validated_and_share_pixels() {
    let bytes = include_bytes!("../../../assets/icons/tide/ui/browser.png");
    let good = WindowIcon::parse(bytes).expect("bundled PNG");
    let other = good.clone();
    assert!(Arc::ptr_eq(&good.0.1, &other.0.1));
    let mut invalid = bytes.to_vec();
    invalid[28] ^= 1;
    assert!(WindowIcon::parse(&invalid).is_none());
    for size in [0u32, 7, 513, u32::MAX] {
        invalid[16..20].copy_from_slice(&size.to_be_bytes());
        assert!(WindowIcon::parse(&invalid).is_none());
    }
    for end in [0, 8, 32, 33, bytes.len() - 1] {
        assert!(WindowIcon::parse(&bytes[..end]).is_none());
    }
    invalid.resize(orbita_abi::nr::VIEW_ICON_MAX + 1, 0);
    assert!(WindowIcon::parse(&invalid).is_none());
}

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
    typed: alloc::collections::VecDeque<char>,
    deadline: Option<u64>,
    queued_input: Option<f64>,
    delivered_input: Option<f64>,
    queued_access: Access,
    delivered_access: Access,
}

impl Mailbox {
    /// Record a wait in monotonic milliseconds. Zero means no deadline.
    pub fn wait(&mut self, now: u64, timeout: u64) {
        self.delivered_input = None;
        self.finish_clipboard();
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
            self.typed.clear();
            self.queued_input = None;
            self.delivered_input = None;
            self.queued_access = Access::None;
            self.finish_clipboard();
        } else {
            self.poll_client(input, || action().map(WindowEvent::from));
        }
    }

    /// Enqueue one focused client action without overwriting an older event.
    /// A snapshot stays paired with its key through the parked wait.
    pub fn poll_client(&mut self, input: Option<f64>, action: impl FnOnce() -> Option<WindowEvent>) {
        if self.event.is_none() && self.typed.is_empty() && let Some(next) = action() {
            self.event = Some(next.word);
            self.queued_input = input;
            self.queued_access = next.access;
        }
    }

    /// Attribute the first visible response to the delivered action once.
    pub fn response_time(&mut self) -> Option<f64> {
        self.delivered_input.take()
    }

    /// Inspect an ordinary mouse-button edge without consuming the event,
    /// coordinates, pressure, clipboard access, or the input timestamp.
    #[cfg(any(test, feature = "source-window"))]
    pub fn queued_mouse_button(&self, input: f64) -> Option<bool> {
        use orbita_abi::window::FrameInput;
        if self.queued_input != Some(input) {
            return None;
        }
        match FrameInput::decode(self.event?)? {
            FrameInput::Press { .. } => Some(true),
            FrameInput::Release { .. } => Some(false),
            _ => None,
        }
    }

    /// Whether a parked request has a result.
    pub fn ready(&self, now: u64) -> bool {
        self.event.is_some() || !self.typed.is_empty()
            || self.deadline.is_some_and(|deadline| now >= deadline)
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
        if self.event.is_none() && let Some(word) = self.take_text() {
            return Some(word);
        }
        self.delivered_access = core::mem::take(&mut self.queued_access);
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
    fn inspecting_a_button_keeps_queue_order_and_timing() {
        use orbita_abi::window::FrameInput::*;
        let mut inbox = Mailbox::default();
        for (input, expected) in [
            (Press { x: 6, y: 8 }, Some(true)),
            (Move { x: 7, y: 9 }, None),
            (Release { x: 7, y: 9 }, Some(false)),
            (Resize { width: 64, height: 48, maximized: false }, None),
        ] {
            let word = input.encode().unwrap();
            inbox.poll_timed(true, Some(1.2), || Some(word));
            assert_eq!(inbox.queued_mouse_button(1.1), None);
            assert_eq!(inbox.queued_mouse_button(1.2), expected);
            assert_eq!(inbox.queued_mouse_button(1.2), expected);
            assert_eq!(inbox.take(100), Some(word));
            assert_eq!(inbox.response_time(), Some(1.2));
            assert_eq!(inbox.queued_mouse_button(1.2), None);
        }
        inbox.poll(false, || None);
        assert_eq!(inbox.queued_mouse_button(1.2), None);
        assert!(inbox.closed());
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

/// Single outstanding workspace operation. Both directions retain ownership
/// until the recipient has enough space and acknowledges the current phase.
#[derive(Default)]
pub struct Exchange(Phase);

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Pending(Vec<u8>),
    Awaiting(Option<Arc<BitmapWallpaper>>),
    Replied(Vec<u8>, Option<Arc<BitmapWallpaper>>),
}

impl Exchange {
    fn valid(packet: &[u8]) -> bool {
        !packet.is_empty() && packet.len() <= orbita_abi::nr::WORKSPACE_LIMIT
            && core::str::from_utf8(packet).is_ok()
    }

    /// Whether a new request can be queued.
    pub fn idle(&self) -> bool { matches!(self.0, Phase::Idle) }

    /// Transfer a validated request if the previous one has completed.
    pub fn send(&mut self, packet: Vec<u8>) -> bool {
        if !self.idle() || !Self::valid(&packet) { return false; }
        self.0 = Phase::Pending(packet);
        true
    }

    /// Move the request out once the receiving application can fit it.
    pub fn receive(&mut self, capacity: usize) -> Option<Vec<u8>> {
        let Phase::Pending(data) = &mut self.0 else { return None };
        if data.len() > capacity { return None; }
        let data = core::mem::take(data);
        self.0 = Phase::Awaiting(None);
        Some(data)
    }

    /// Only the registered browser may supply one RGB surface for a consumed
    /// request. The name comes from the kernel launch record, never the URL.
    pub fn accepts_frame(&self, workspace: Option<&str>) -> bool {
        workspace == Some("browser") && matches!(self.0, Phase::Awaiting(None))
    }

    /// Hold the immutable surface until its text response is acknowledged.
    /// This also rechecks the state after an application processor yields.
    pub fn stage_frame(&mut self, workspace: Option<&str>, image: Arc<BitmapWallpaper>) -> bool {
        if !self.accepts_frame(workspace) { return false; }
        self.0 = Phase::Awaiting(Some(image));
        true
    }

    /// Accept exactly one response to a consumed request.
    pub fn reply(&mut self, packet: &[u8]) -> bool {
        let Phase::Awaiting(frame) = &mut self.0 else { return false };
        if !Self::valid(packet) { return false; }
        self.0 = Phase::Replied(packet.to_vec(), frame.take());
        true
    }

    /// Hand text and its optional surface to the original sender in one operation.
    pub fn collect_with_frame(&mut self) -> Option<(Vec<u8>, Option<Arc<BitmapWallpaper>>)> {
        let Phase::Replied(data, frame) = &mut self.0 else { return None };
        let reply = (core::mem::take(data), frame.take());
        self.0 = Phase::Idle;
        Some(reply)
    }

    /// Consume only the text response and release the slot.
    pub fn collect(&mut self) -> Option<Vec<u8>> {
        self.collect_with_frame().map(|(packet, _)| packet)
    }
}

#[cfg(test)]
mod exchange_tests {
    use super::*;

    #[test]
    fn one_surface_follows_its_reply_and_never_another_request() {
        let mut e = Exchange::default();
        let frame = Arc::new(BitmapWallpaper::from_rgb24(2, 1, &[9; 6]).unwrap());
        assert!(!e.stage_frame(Some("browser"), frame.clone()));
        assert!(e.send(b"open\nservo:https://example.org".to_vec()));
        assert!(!e.accepts_frame(Some("browser")));
        e.receive(128).unwrap();
        for other in [None, Some("editor"), Some("preferences"), Some("Browser")] {
            assert!(!e.stage_frame(other, frame.clone()));
        }
        assert!(e.stage_frame(Some("browser"), frame.clone()));
        assert!(!e.stage_frame(Some("browser"), frame.clone()));
        assert!(!e.reply(&[0xff]));
        assert!(e.collect_with_frame().is_none());
        assert!(e.reply(b"page"));
        assert!(!e.accepts_frame(Some("browser")));
        let (data, image) = e.collect_with_frame().unwrap();
        assert_eq!(data, b"page");
        assert!(Arc::ptr_eq(&frame, &image.unwrap()));
        assert!(e.send(b"reload".to_vec()));
        e.receive(128).unwrap();
        assert!(e.reply(b"error"));
        assert!(e.collect_with_frame().unwrap().1.is_none());
        assert_eq!(Arc::strong_count(&frame), 1);
    }

    #[test]
    fn exchange_preserves_order_and_short_reads() {
        let mut e = Exchange::default();
        assert!(!e.reply(b"unsolicited"));
        assert!(e.send(b"request".to_vec()));
        assert!(!e.send(b"overwrite".to_vec()));
        assert_eq!(e.receive(3), None);
        assert_eq!(e.collect(), None);
        assert_eq!(e.receive(7).unwrap(), b"request");
        assert_eq!(e.receive(7), None);
        assert!(!e.reply(&[255]));
        assert!(e.reply(b"response"));
        assert!(!e.reply(b"duplicate"));
        assert!(!e.idle());
        assert_eq!(e.collect().unwrap(), b"response");
        assert!(e.idle());
    }

    #[test]
    fn exchange_rejects_invalid_or_unbounded_packets() {
        let mut e = Exchange::default();
        assert!(!e.send(Vec::new()));
        assert!(!e.send(alloc::vec![0xff]));
        assert!(!e.send(alloc::vec![0; orbita_abi::nr::WORKSPACE_LIMIT + 1]));
        assert!(e.idle());
    }
}
