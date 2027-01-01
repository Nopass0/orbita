//! Fixed hints for a private source launch that never creates a first window.
//! The input is the existing local tail of one completed primary stderr write.
//! Neither that text nor a second copy is retained in these counters.
use super::{WINDOW_TAIL, record};

// Bit positions are shared with scripts/desktop_origin_progress.py. Treat
// strings as untrusted diagnostic labels, never as a success or failure code.
fn topics(data: &[u8]) -> u32 {
    let Ok(text) = core::str::from_utf8(data) else {
        return 0;
    };
    if text.chars().any(|ch| {
        ch.is_control() && !matches!(ch, '\n' | '\r' | '\t')
            || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }) {
        return 0;
    }
    let mut lines = text.lines();
    let mut first = lines.next().unwrap_or_default();
    let mut flags = 0;
    if first == "A JavaScript error occurred in the main process" {
        flags |= 1;
        first = lines.next().unwrap_or_default();
    }
    if first == "Uncaught Exception:" {
        flags |= 2;
        first = lines.next().unwrap_or_default();
    }
    // Never search the body, source path, stack frames or arbitrary later
    // lines for a second header. Only the two exact prologues above may wrap
    // a diagnostic on the next line.
    let category = match first {
        s if s.starts_with("SyntaxError: ") => 2,
        s if s.starts_with("Error: Cannot find module ")
            || s.starts_with("Error [ERR_MODULE_NOT_FOUND]: ") =>
        {
            3
        }
        s if s.starts_with("Error [ERR_DLOPEN_FAILED]: ")
            || s.starts_with("Error: Module did not self-register: ") =>
        {
            4
        }
        s if s.starts_with("Error: ENOENT: ") => 5,
        s if s.starts_with("Error: EACCES: ") || s.starts_with("Error: EPERM: ") => 6,
        "ReferenceError: WebAssembly is not defined" => 7,
        s if s.starts_with("ReferenceError: ") => 8,
        s if s.starts_with("TypeError: ") => 9,
        s if s.starts_with("RangeError: ") => 10,
        s if flags == 0 && s.starts_with('[') => {
            match record::classify(s.as_bytes(), false, false) {
                record::Tag::Log("Error" | "Fatal", domain, _) => match domain {
                    "V8" => 11,
                    "Wayland" => 12,
                    "Dbus" => 13,
                    "Graphics" => 14,
                    "Sandbox" => 15,
                    _ => return 0,
                },
                _ => return 0,
            }
        }
        _ => return flags,
    };
    flags | (1 << category)
}

pub(super) fn accept(totals: &mut [u32; 3], tail: &[u8], len: usize, joined: bool) {
    totals[0] = totals[0].saturating_add(1);
    if joined || len > WINDOW_TAIL || len > tail.len() || !tail.ends_with(b"\n") {
        return;
    }
    totals[1] = totals[1].saturating_add(1);
    totals[2] |= topics(&tail[tail.len() - len..]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::console::{Capture, Channel};

    #[test]
    fn only_one_header_or_an_exact_main_process_prologue_may_classify_a_write() {
        assert_eq!(topics(b"A JavaScript error occurred in the main process\r\nUncaught Exception:\nSyntaxError: invalid token\n    at hidden\n"), 7);
        for (bit, text) in [
            (3, "Error [ERR_MODULE_NOT_FOUND]: private"),
            (4, "Error [ERR_DLOPEN_FAILED]: private"),
            (5, "Error: ENOENT: private"),
            (6, "Error: EPERM: private"),
            (7, "ReferenceError: WebAssembly is not defined"),
            (8, "ReferenceError: private"),
            (9, "TypeError: private"),
            (10, "RangeError: private"),
            (11, "[ERROR:v8/private.cc(3)] private"),
            (12, "[ERROR:wayland_connection.cc(3)] private"),
            (13, "[ERROR:bus.cc(3)] private"),
            (14, "[ERROR:gpu_process_host.cc(3)] private"),
            (15, "[FATAL:sandbox_linux.cc(3)] private"),
        ] {
            assert_eq!(topics(text.as_bytes()), 1 << bit, "{text}");
        }
        for line in [
            "private\nError: Cannot find module 'hidden'\n",
            "private SyntaxError: hidden\n",
            "TypeError: hidden\u{202e}\n",
            "[WARNING:bus.cc(3)] SyntaxError: hidden\n",
            "[ERROR:unrelated.cc(3)] [ERROR:bus.cc(3)] hidden\n",
        ] {
            assert_eq!(topics(line.as_bytes()), 0);
        }
        assert_eq!(topics(b"SyntaxError: \xff\n"), 0);
    }

    #[test]
    fn siblings_fragments_and_failed_writes_cannot_create_primary_topics() {
        let mut c = Capture {
            window: true,
            startup_messages: Some([0; 3]),
            ..Default::default()
        };
        let mut call = |pid, data: &[u8], fail| {
            c.begin_call();
            let result = c.write(Channel::Error, data);
            c.finish_write(pid, pid, 1, if fail { Err(14) } else { result });
        };
        call(2, b"SyntaxError: child\n", false);
        call(1, b"Error: ENOENT: denied\n", true);
        call(1, b"Error: ", false);
        call(1, b"SyntaxError: joined\n", false);
        call(1, &[b'a'; WINDOW_TAIL + 1], false);
        call(1, b"\n", false);
        assert_eq!(c.startup_messages, Some([4, 0, 0]));
        c.begin_call();
        let a = c.write(Channel::Error, b"TypeError: ").unwrap();
        let b = c.write(Channel::Error, b"one vector\n").unwrap();
        c.finish_write(1, 1, 20, Ok(a + b));
        assert_eq!(c.startup_messages, Some([5, 1, 1 << 9]));
        c.before_breakpoint();
        c.begin_call();
        let out = c.write(Channel::Error, b"RangeError: after crash\n");
        c.finish_write(1, 1, 1, out);
        assert_eq!(c.startup_messages, Some([5, 1, 1 << 9]));
    }
}
