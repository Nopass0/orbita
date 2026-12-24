//! Turn a bounded byte stream into the terminal model's safe plain text.
use crate::scrollback::Scrollback;
use std::io::{self, Read, Write};

const MAX_INPUT: usize = 64 * 1024;
const MAX_HISTORY: usize = 64;
const MAX_ROW: usize = 256;

/// Render at most 64 completed rows and the current row, each up to 256 bytes.
///
/// The source is read incrementally up to 64 KiB plus one overflow byte.
/// Source errors and oversized input return an error before writing output.
/// This is a plain-text preview, not a terminal session or an ANSI interpreter.
///
/// ```
/// use terminal_session_probe::transcript::preview;
/// let mut output = Vec::new();
/// preview(&b"waiting\rready\nnext"[..], &mut output)?;
/// assert_eq!(output, b"readyng\nnext\n");
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn preview(source: impl Read, output: impl Write) -> io::Result<()> {
    preview_tail(source, output, MAX_HISTORY)
}

/// Preview at most `history_rows` completed rows followed by the live row.
///
/// `source` and `output` use the same limits as [preview]. Valid history sizes
/// are 1 to 64 inclusive. An invalid size returns `InvalidInput` before
/// reading the source or writing output.
///
/// ```
/// use terminal_session_probe::transcript::preview_tail;
/// let mut output = Vec::new();
/// preview_tail(&b"one\ntwo\nthree"[..], &mut output, 1)?;
/// assert_eq!(output, b"two\nthree\n");
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn preview_tail(mut source: impl Read, mut output: impl Write, history_rows: usize) -> io::Result<()> {
    if !(1..=MAX_HISTORY).contains(&history_rows) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "history rows must be from 1 to 64"));
    }
    let mut model = Scrollback::new(history_rows, MAX_ROW).expect("valid preview limits");
    let mut remaining = MAX_INPUT;
    let mut buffer = [0; 257];
    loop {
        let limit = buffer.len().min(remaining + 1);
        match source.read(&mut buffer[..limit]) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
            Ok(0) => break,
            Ok(n) if n > remaining => return Err(io::Error::new(io::ErrorKind::InvalidData, "transcript exceeds 64 KiB")),
            Ok(n) => {
                model.push(&buffer[..n]);
                remaining -= n;
            }
        }
    }
    model.finish();
    for row in model.lines() {
        writeln!(output, "{row}")?;
    }
    let current: String = model.current().collect();
    if !current.is_empty() {
        writeln!(output, "{current}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_failures_and_excess_input_do_not_write_partial_preview() {
        let mut out = Vec::new();
        let input = vec![b'a'; MAX_INPUT];
        preview(input.as_slice(), &mut out).unwrap();
        assert_eq!(out.len(), MAX_ROW + 1);
        out.clear();
        let rejected = preview(input.as_slice().chain(b"x".as_slice()), &mut out).unwrap_err();
        assert_eq!(rejected.kind(), io::ErrorKind::InvalidData);
        assert!(out.is_empty());
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("fixture failed"))
            }
        }
        assert_eq!(preview(b"first\n".as_slice().chain(Broken), &mut out).unwrap_err().kind(),
            io::ErrorKind::Other);
        assert!(out.is_empty());
    }

    #[test]
    fn tail_retains_the_live_row_and_rejects_bad_history_before_reading() {
        struct Unreadable;
        impl Read for Unreadable {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                panic!("invalid limit must not read")
            }
        }
        let mut out = Vec::new();
        for invalid in [0, 65, usize::MAX] {
            assert_eq!(preview_tail(Unreadable, &mut out, invalid).unwrap_err().kind(), io::ErrorKind::InvalidInput);
            assert!(out.is_empty());
        }
        preview_tail("one\r\nдва\nthree\nfour".as_bytes(), &mut out, 2).unwrap();
        assert_eq!(out, "два\nthree\nfour\n".as_bytes());
        out.clear();
        preview_tail(b"one\ntwo\n".as_slice(), &mut out, 1).unwrap();
        assert_eq!(out, b"two\n");
    }

    #[test]
    fn interrupted_reads_between_bytes_preserve_the_selected_rows() {
        struct Intermittent<'a> {
            bytes: &'a [u8],
            interrupted: bool,
        }
        impl Read for Intermittent<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                self.interrupted = !self.interrupted;
                if self.interrupted {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                self.bytes.read(&mut out[..1])
            }
        }
        let source = Intermittent {
            bytes: "old\r\nпоследняя строка\r\n🧪".as_bytes(),
            interrupted: false,
        };
        let mut out = Vec::new();
        preview_tail(source, &mut out, 1).unwrap();
        assert_eq!(out, "последняя строка\n🧪\n".as_bytes());
    }

    #[test]
    fn split_controls_and_utf8_render_only_plain_rows() {
        struct Single<'a>(&'a [u8]);
        impl Read for Single<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                self.0.read(&mut out[..1])
            }
        }
        let mut out = Vec::new();
        preview(Single("start\r\n\x1b[32mГотово\x1b[0m\n\x1b]0;title\x07🧪".as_bytes()), &mut out).unwrap();
        assert_eq!(out, "start\nГотово\n🧪\n".as_bytes());
    }
}
