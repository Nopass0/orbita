//! Numeric hints for ordinary, uncaptured console writes of a private
//! application. No bytes, dates, versions, paths or task IDs are retained.
use super::WINDOW_TAIL;

#[derive(Default)]
pub(super) struct Plain {
    pub(super) totals: [u32; 3],
    len: usize,
    topic: Option<u32>,
    continuation: bool,
    skipped: u8,
    pub(super) ignored: u8,
}

// One bounded, printable ASCII line in one segment. Never classify a
// substring of arbitrary console text or a new line inside a write.
fn topic(bytes: &[u8]) -> Option<u32> {
    if bytes.len() > WINDOW_TAIL {
        return None;
    }
    let body = bytes.strip_suffix(b"\n")?;
    let line = body.strip_suffix(b"\r").unwrap_or(body);
    if line.is_empty() || !line.iter().all(|b| (32..=126).contains(b)) {
        return None;
    }
    Some(match line {
        b"Starting app." => 1,
        b"Starting updater." => 2,
        b"Quitting secondary instance." => 4,
        s if s.starts_with(b"[Modules] ") => 8,
        s if s.starts_with(b"[Updates] ") => 16,
        s if s.starts_with(b"blackbox: ") => 32,
        _ => 0,
    })
}

// One coarse reason per otherwise unclassified ordinary write. A shape
// never authorizes a second pass over embedded lines or longer fragments.
fn rejected(data: &[u8]) -> u8 {
    if data.len() > WINDOW_TAIL {
        return 1;
    }
    let Some(body) = data.strip_suffix(b"\n") else {
        return 2;
    };
    let body = body.strip_suffix(b"\r").unwrap_or(body);
    if body.is_empty() {
        4
    } else if body.contains(&b'\n') {
        8
    } else if !body.is_ascii() {
        16
    } else {
        32
    }
}

impl Plain {
    pub(super) fn begin(&mut self) {
        self.len = 0;
        self.topic = None;
    }

    pub(super) fn accept(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        self.topic = if self.len != 0 {
            self.skipped = 128;
            None
        } else if self.continuation {
            self.skipped = 64;
            None
        } else {
            let marker = topic(data);
            if marker.is_none() {
                self.skipped = rejected(data);
            }
            marker
        };
        self.len = self.len.saturating_add(data.len());
        self.continuation = !data.ends_with(b"\n");
    }

    pub(super) fn finish(&mut self, pid: u64, number: u64, result: Result<u64, i32>) {
        let len = core::mem::take(&mut self.len);
        if pid != 1 || len == 0 || !matches!(number, 1 | 20) || result != Ok(len as u64) {
            return;
        }
        self.totals[0] = self.totals[0].saturating_add(1);
        if let Some(mask) = self.topic {
            self.totals[1] = self.totals[1].saturating_add(1);
            self.totals[2] |= mask;
        } else {
            self.ignored |= self.skipped;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_shape_of_an_unclassified_write_survives() {
        for (parts, expected) in [
            (&[b"\r\n".as_slice()][..], 4),
            (&[b"private\nStarting app.\n".as_slice()][..], 8),
            (&[b"blackbox: \xff\n".as_slice()][..], 16),
            (&[b"blackbox: \x1b[0m\n".as_slice()][..], 32),
            (&[b"Starting ".as_slice(), b"app.\n"][..], 128),
        ] {
            let mut out = Plain::default();
            for (pid, ok) in [(2, true), (1, false), (1, true)] {
                out.begin();
                for bytes in parts {
                    out.accept(bytes);
                }
                out.finish(pid, 20, if ok { Ok(out.len as u64) } else { Err(5) });
                assert_eq!(out.ignored, if pid == 1 && ok { expected } else { 0 });
            }
            assert_eq!(out.totals, [1, 0, 0]);
        }
        let mut out = Plain::default();
        for bytes in [
            b"part".as_slice(),
            b"Starting app.\n",
            &[b'X'; WINDOW_TAIL + 1],
        ] {
            out.begin();
            out.accept(bytes);
            out.finish(1, 1, Ok(bytes.len() as u64));
        }
        assert_eq!(out.ignored, 1 | 2 | 64);
        assert_eq!(out.totals, [3, 0, 0]);
    }

    #[test]
    fn console_hints_require_one_complete_bounded_line() {
        for (data, expected) in [
            (b"Starting app.\n".as_slice(), 1),
            (b"Starting updater.\r\n", 2),
            (b"Quitting secondary instance.\n", 4),
            (b"[Modules] private\n", 8),
            (b"[Updates] private\n", 16),
            (b"blackbox: private\n", 32),
            (b"private Starting app.\n", 0),
            (b"Starting app. private\n", 0),
        ] {
            assert_eq!(topic(data), Some(expected));
        }
        for data in [
            b"Starting app.".as_slice(),
            b"private\nStarting updater.\n",
            b"Starting app.\nprivate\n",
            b"blackbox: x\x1b\n",
            b"[Updates] \xff\n",
            b"\n",
            b"\r\n",
        ] {
            assert_eq!(topic(data), None);
        }
        let mut long = [b'x'; WINDOW_TAIL + 1];
        long[WINDOW_TAIL] = b'\n';
        assert_eq!(topic(&long), None);
    }

    #[test]
    fn only_delivered_primary_writes_count_without_joining_unrelated_fragments() {
        let mut out = Plain::default();
        let mut send = |pid, n, parts: &[&[u8]], result| {
            out.begin();
            for data in parts {
                out.accept(data);
            }
            out.finish(pid, n, result);
            out.totals
        };
        let app = b"Starting app.\n".as_slice();
        let done = Ok(app.len() as u64);
        assert_eq!(send(2, 1, &[app], done), [0; 3]);
        assert_eq!(send(1, 1, &[app], Err(14)), [0; 3]);
        assert_eq!(send(1, 1, &[app], Ok(1)), [0; 3]);
        assert_eq!(send(1, 1, &[b"prefix "], Ok(7)), [1, 0, 0]);
        assert_eq!(send(1, 1, &[app], done), [2, 0, 0]);
        assert_eq!(send(1, 20, &[&app[..2], &app[2..]], done), [3, 0, 0]);
        assert_eq!(send(1, 20, &[b"", app], done), [4, 1, 1]);
        assert_eq!(send(1, 1, &[b"other\n"], Ok(6)), [5, 2, 1]);
    }
}
