//! Bounded diagnostics for one document. Console evaluations are normal
//! QuickJS jobs, with the same sandbox, time budget and visibility rules.
use alloc::{collections::VecDeque, format, string::String};
const KEEP: usize = 64;
pub(in crate::apps::browser) const COMMAND: usize = 2048;

pub(in crate::apps::browser) struct Line {
    pub level: u8,
    pub text: String,
    pub at: u64,
    // Render a stable stamp. The command row switches to its measured
    // round trip exactly once. No new timestamp text on subsequent frames.
    pub stamp: String,
}

#[derive(Default)]
pub(in crate::apps::browser) struct Console {
    pub rows: VecDeque<Line>,
    pub revision: u64,
    request: Option<(String, Option<u32>)>,
    in_flight: Option<u64>,
}

impl Console {
    pub fn push(&mut self, now: u64, level: u8, message: &str) {
        self.revision = self.revision.wrapping_add(1);
        if level == 6 {
            self.rows.clear();
            return;
        }
        if self.rows.len() >= KEEP {
            self.rows.pop_front();
        }
        self.rows.push_back(Line {
            level,
            at: now,
            stamp: format!("{:02}:{:02}.{:02}", now / 60_000 % 60, now / 1000 % 60, now / 10 % 100),
            text: super::super::inspect::label(message, 256),
        });
    }
    pub fn evaluate(&mut self, code: &str, selected: Option<u32>) -> bool {
        let code = code.trim();
        if code.is_empty() || code.len() > COMMAND || self.pending() {
            return false;
        }
        self.request = Some((String::from(code), selected));
        true
    }
    pub fn pending(&self) -> bool {
        self.request.is_some() || self.in_flight.is_some()
    }
    pub fn cancel(&mut self) {
        self.request = None;
        self.in_flight = None;
    }
    /// Only the evaluation batch owns this interval. Subsequent animation
    /// frames, timers, fetches or promises cannot prolong a completed command.
    pub(super) fn finish(&mut self, now: u64) {
        let Some(start) = self.in_flight.take() else { return };
        if let Some(line) = self.rows.back_mut().filter(|l| l.level == 7 && l.at == start) {
            let ms = now.saturating_sub(start);
            line.stamp = if ms == 0 {
                String::from("<1 ms")
            } else if ms < 10_000 {
                format!("{ms} ms")
            } else {
                format!("{}.{:01} s", ms / 1000, ms / 100 % 10)
            };
        }
    }
    pub(super) fn take(&mut self, now: u64) -> Result<Option<String>, super::Fault> {
        let Some((code, key)) = self.request.take() else {
            return Ok(None);
        };
        self.push(now, 7, &code);
        self.in_flight = Some(now);
        serde_json::to_string(&(5, code, key))
            .map(Some)
            .map_err(|_| super::Fault::Capacity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completed_command_never_ticks_again_and_does_not_block_the_next_one() {
        let mut log = Console::default();
        assert!(log.evaluate("7*6", None));
        assert!(log.take(1_011).unwrap().is_some());
        assert!(log.pending());
        assert!(!log.evaluate("2+2", None));
        log.finish(1_043);
        log.push(1_043, 5, "42");
        assert!(!log.pending());
        assert_eq!(log.rows[0].stamp, "32 ms");
        assert_eq!(log.rows[1].stamp, "00:01.04");
        log.finish(901_123);
        assert_eq!(log.rows[0].stamp, "32 ms");
        assert_eq!(log.rows[1].stamp, "00:01.04");
        assert!(log.evaluate("console.clear()", None));
        log.take(910_000).unwrap();
        log.push(910_000, 6, "");
        log.finish(920_000);
        assert!(log.rows.is_empty());
        assert!(!log.pending());
    }

    #[test]
    fn console_is_bounded_and_commands_never_become_native_events() {
        let mut console = Console::default();
        for i in 0..100u64 {
            console.push(i, 1, "example\n\u{202e}\0");
        }
        assert_eq!(console.rows.len(), KEEP);
        assert_eq!(console.rows[0].at, 36);
        assert!(!console.rows[0].text.contains(['\n', '\u{202e}', '\0']));
        assert!(!console.evaluate(&"a".repeat(COMMAND + 1), None));
        assert!(console.evaluate("  8+12 ", Some(42)));
        assert!(!console.evaluate("8*12", None));
        assert_eq!(console.take(101).unwrap().unwrap(), r#"[5,"8+12",42]"#);
        assert!(console.take(102).unwrap().is_none());
        console.push(102, 6, "");
        assert!(console.rows.is_empty());
    }
}
