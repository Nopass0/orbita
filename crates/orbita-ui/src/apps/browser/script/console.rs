//! Bounded diagnostics for one document. Console evaluations are normal
//! QuickJS jobs, with the same sandbox, time budget and visibility rules.
use alloc::{collections::VecDeque, string::String};
const KEEP: usize = 64;
pub(in crate::apps::browser) const COMMAND: usize = 2048;

pub(in crate::apps::browser) struct Line {
    pub level: u8,
    pub text: String,
    pub at: u64,
}

#[derive(Default)]
pub(in crate::apps::browser) struct Console {
    pub rows: VecDeque<Line>,
    pub revision: u64,
    request: Option<(String, Option<u32>)>,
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
            text: super::super::inspect::label(message, 256),
        });
    }
    pub fn evaluate(&mut self, code: &str, selected: Option<u32>) -> bool {
        let code = code.trim();
        if code.is_empty() || code.len() > COMMAND || self.request.is_some() {
            return false;
        }
        self.request = Some((String::from(code), selected));
        true
    }
    pub fn pending(&self) -> bool {
        self.request.is_some()
    }
    pub fn cancel(&mut self) {
        self.request = None;
    }
    pub(super) fn take(&mut self, now: u64) -> Result<Option<String>, super::Fault> {
        let Some((code, key)) = self.request.take() else {
            return Ok(None);
        };
        self.push(now, 7, &code);
        serde_json::to_string(&(5, code, key))
            .map(Some)
            .map_err(|_| super::Fault::Capacity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
