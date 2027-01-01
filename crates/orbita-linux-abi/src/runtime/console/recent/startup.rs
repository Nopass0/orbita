//! Fixed hints for a private source launch that never creates a first window.
//! Complete lines may span consecutive writes by the same primary thread.
//! Neither that text nor a second copy is retained in these counters.
use super::{WINDOW_TAIL, record};

// Bit positions are shared with scripts/desktop_origin_progress.py. Treat
// strings as untrusted diagnostic labels, never as a success or failure code.
fn classify(data: &[u8], details: &mut [u32; 2]) -> u32 {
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
            match record::startup(s, details) {
                record::Tag::Log("Error" | "Fatal", domain, _) => match domain {
                    "V8" => 11,
                    "Wayland" => 12,
                    "Dbus" => 13,
                    "Graphics" => 14,
                    "Sandbox" => 15,
                    "Process" => 16,
                    "Thread" => 17,
                    "Ipc" => 18,
                    "Memory" => 19,
                    "Files" => 20,
                    "Renderer" => 21,
                    "Network" => 22,
                    "Base" => 23,
                    "Browser" => 24,
                    "Service" => 25,
                    "Media" => 26,
                    "Ui" => 27,
                    _ => 28,
                },
                record::Tag::Log("Warning", _, _) => 29,
                record::Tag::Log("Info", _, _) => 30,
                _ => return 0,
            }
        }
        _ => return flags,
    };
    flags | (1 << category)
}

pub(super) fn accept(
    totals: &mut [u32; 6],
    details: &mut [u32; 2],
    partial: &mut Option<(u64, usize)>,
    tid: u64,
    tail: &[u8],
    len: usize,
    joined: bool,
) {
    totals[0] = totals[0].saturating_add(1);
    let previous = partial.take();
    let size = if joined {
        let Some((owner, prior)) = previous else {
            return;
        };
        if owner != tid {
            return;
        }
        prior.saturating_add(len)
    } else {
        len
    };
    if size > WINDOW_TAIL || size > tail.len() {
        totals[5] = totals[5].saturating_add(1);
        return;
    }
    let record = &tail[tail.len() - size..];
    if !record.ends_with(b"\n") {
        // A second line may already belong to a body or a stack trace.
        // Never search it for an apparent new header.
        if !record.contains(&b'\n') {
            *partial = Some((tid, size));
        }
        return;
    }
    let counter = if joined { 3 } else { 1 };
    totals[counter] = totals[counter].saturating_add(1);
    totals[counter + 1] |= classify(record, details);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::console::{Capture, Channel};

    fn topics(data: &[u8]) -> u32 {
        classify(data, &mut [0; 2])
    }

    #[test]
    fn library_categories_require_an_attributed_chromium_error() {
        let mut c = Capture {
            window: true,
            startup_messages: Some([0; 6]),
            ..Default::default()
        };
        let denied = b"[ERROR:native_library.cc:12] Permission denied\n";
        write(&mut c, 2, 7, denied, true);
        write(&mut c, 1, 7, denied, false);
        write(&mut c, 1, 7, b"[WARNING:native_library.cc:12] Permission denied\n", true);
        write(&mut c, 1, 7, b"private\n[ERROR:native_library.cc:12] Permission denied\n", true);
        write(&mut c, 1, 7, b"[ERROR:private.cc:12] hidden\x1b[0m\n", true);
        assert_eq!(c.recent.details, [0; 2]);
        write(&mut c, 1, 7, denied, true);
        assert_eq!(c.recent.details, [1 << 3, 1 << 8]);
        write(&mut c, 1, 9, b"[42:0101/042345.1:ERROR:private.cc:9] hidden: cannot open ", true);
        assert_eq!(c.recent.details, [1 << 3, 1 << 8]);
        write(&mut c, 1, 9, b"shared object file: No such file or directory\n", true);
        assert_eq!(c.recent.details, [(1 << 3) | 1, (1 << 8) | (1 << 2)]);
        write(&mut c, 1, 9, b"[FATAL:native_library.cc:17] Invalid argument\n", true);
        assert_eq!(c.recent.details, [(1 << 3) | 1 | (1 << 5), (1 << 8) | (1 << 2)]);
    }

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
            (13, "[42:0101/042345.123456:ERROR:dbus/bus.cc:17] private"),
            (18, "[42:9:0101/042345.123456:ERROR:ipc/channel_posix.cc(17)] private"),
            (20, "[ERROR:file_posix.cc(77)] private"),
            (28, "[ERROR:unrelated.cc(3)] [ERROR:bus.cc(3)] hidden"),
            (29, "[WARNING:bus.cc(3)] SyntaxError: hidden"),
            (30, "[INFO:gpu_init.cc(3)] private"),
        ] {
            assert_eq!(topics(text.as_bytes()), 1 << bit, "{text}");
        }
        for line in [
            "private\nError: Cannot find module 'hidden'\n",
            "private SyntaxError: hidden\n",
            "TypeError: hidden\u{202e}\n",
            "[42:x:0101/042345.123456:ERROR:dbus/bus.cc:17] private\n",
            "[42:0101/042345.:ERROR:dbus/bus.cc:17] private\n",
        ] {
            assert_eq!(topics(line.as_bytes()), 0);
        }
        assert_eq!(topics(b"SyntaxError: \xff\n"), 0);
    }

    fn write(c: &mut Capture, pid: u64, tid: u64, bytes: &[u8], ok: bool) {
        c.begin_call();
        let result = c.write(Channel::Error, bytes);
        c.finish_write(pid, tid, 1, if ok { result } else { Err(14) });
    }

    #[test]
    fn a_header_can_span_multiple_calls_and_a_tail_move_without_copying_message_text() {
        let mut c = Capture {
            window: true,
            startup_messages: Some([0; 6]),
            ..Default::default()
        };
        let mut full = [b'a'; WINDOW_TAIL];
        full[WINDOW_TAIL - 1] = b'\n';
        write(&mut c, 1, 4, &full, true);
        write(&mut c, 1, 7, b"[42:0101/042345", true);
        write(&mut c, 1, 7, b".123456:ERROR:dbus/bus.cc:17] private", true);
        assert_eq!(c.startup_messages, Some([3, 1, 0, 0, 0, 0]));
        write(&mut c, 1, 7, b"\n", true);
        assert_eq!(c.startup_messages, Some([4, 1, 0, 1, 1 << 13, 0]));
        write(&mut c, 1, 8, b"Error: Cannot ", true);
        write(&mut c, 1, 8, b"find module 'not in report'\n", true);
        assert_eq!(c.startup_messages, Some([6, 1, 0, 2, (1 << 13) | 8, 0]));
        assert_eq!(c.err.len(), WINDOW_TAIL);
    }

    #[test]
    fn an_intervening_writer_truncation_or_partial_body_never_supplies_a_header() {
        for change in 0..6 {
            let mut c = Capture {
                window: true,
                startup_messages: Some([0; 6]),
                ..Default::default()
            };
            write(&mut c, 1, 7, b"Type", true);
            match change {
                0 => write(&mut c, 1, 8, b"Error: hidden\n", true),
                1 => write(&mut c, 2, 7, b"Error: hidden\n", true),
                2 => write(&mut c, 1, 7, b"Error: hidden\n", false),
                3 => {
                    write(&mut c, 1, 7, &[b'x'; WINDOW_TAIL], true);
                    write(&mut c, 1, 7, b"Error: hidden\n", true);
                }
                4 => {
                    write(&mut c, 1, 7, b"ignored\nType", true);
                    write(&mut c, 1, 7, b"Error: hidden\n", true);
                }
                _ => {
                    c.begin_call();
                    let _ = c.write(Channel::Error, b"x");
                    write(&mut c, 1, 7, b"Error: hidden\n", true);
                }
            }
            let [_, _, direct, joined, extra, clipped] = c.startup_messages.unwrap();
            assert_eq!((direct, joined, extra), (0, 0, 0), "case {change}");
            assert_eq!(clipped, u32::from(change == 3));
        }
    }

    #[test]
    fn siblings_fragments_and_failed_writes_cannot_create_primary_topics() {
        let mut c = Capture {
            window: true,
            startup_messages: Some([0; 6]),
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
        assert_eq!(c.startup_messages, Some([4, 0, 0, 1, 0, 1]));
        c.begin_call();
        let a = c.write(Channel::Error, b"TypeError: ").unwrap();
        let b = c.write(Channel::Error, b"one vector\n").unwrap();
        c.finish_write(1, 1, 20, Ok(a + b));
        assert_eq!(c.startup_messages, Some([5, 1, 1 << 9, 1, 0, 1]));
        c.before_breakpoint();
        c.begin_call();
        let out = c.write(Channel::Error, b"RangeError: after crash\n");
        c.finish_write(1, 1, 1, out);
        assert_eq!(c.startup_messages, Some([5, 1, 1 << 9, 1, 0, 1]));
    }
}
