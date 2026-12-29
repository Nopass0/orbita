//! Bounded stack storage for routine diagnostics on a latency-sensitive path.
//! No UART lock is held between calls. Fault and panic logs stay synchronous.

use core::fmt::{self, Write};

pub(super) struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Write for Text<N> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let out = self.bytes[self.len..]
            .get_mut(..s.len())
            .ok_or(fmt::Error)?;
        out.copy_from_slice(s.as_bytes());
        self.len += s.len();
        Ok(())
    }
}

impl<const N: usize> Text<N> {
    pub(super) const fn empty() -> Self {
        Self { bytes: [0; N], len: 0 }
    }

    pub(super) fn append(&mut self, args: fmt::Arguments<'_>) -> bool {
        let mark = self.len;
        if self.write_fmt(args).and_then(|()| self.write_char('\n')).is_ok() {
            true
        } else {
            self.len = mark;
            false
        }
    }

    pub(super) fn lines(&mut self) -> impl Iterator<Item = &str> {
        let n = core::mem::take(&mut self.len);
        // Write::write_str accepts only UTF-8. Failed appends roll back
        // to a complete record, never to the middle of a character.
        core::str::from_utf8(&self.bytes[..n])
            .expect("record UTF-8")
            .split_terminator('\n')
    }
}

/// A short sequence of diagnostic lines owned by one operation. Every line
/// is formatted into private storage. A record that does not fit drains
/// earlier lines and is printed directly, in full. Dropping flushes errors.
pub struct DeferredRecords<const N: usize> {
    text: Text<N>,
    output: fn(fmt::Arguments<'_>),
}

impl<const N: usize> Default for DeferredRecords<N> {
    fn default() -> Self {
        Self {
            text: Text::empty(),
            output: crate::log_record_fmt,
        }
    }
}

impl<const N: usize> DeferredRecords<N> {
    /// Queue one line, including its end delimiter. Use only pure formatters,
    /// since a slow-path record may be formatted again after overflow.
    pub fn push(&mut self, args: fmt::Arguments<'_>) {
        if !self.text.append(args) {
            self.flush();
            (self.output)(args);
        }
    }

    /// Emit each complete record once, in order. An empty drain is a no-op.
    pub fn flush(&mut self) {
        self.flush_to(self.output);
    }

    /// Transfer completed lines to a bounded sink. Any subsequent error
    /// or dropped buffer still uses its original synchronous destination.
    pub fn flush_to(&mut self, output: fn(fmt::Arguments<'_>)) {
        for line in self.text.lines() {
            output(format_args!("{line}"));
        }
    }
}

impl<const N: usize> Drop for DeferredRecords<N> {
    fn drop(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::{cell::RefCell, format, string::String, vec::Vec};

    std::thread_local! {
        static OUTPUT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn logger<const N: usize>() -> DeferredRecords<N> {
        let mut logger = DeferredRecords::default();
        logger.output = |args| OUTPUT.with(|o| o.borrow_mut().push(format!("{args}")));
        logger
    }

    fn drain() -> Vec<String> {
        OUTPUT.with(|o| o.take())
    }

    #[test]
    fn no_early_output_and_exactly_once_on_return() {
        let mut log = logger::<16>();
        log.push(format_args!("reader {}", 7));
        log.push(format_args!("client"));
        assert!(drain().is_empty());
        log.flush();
        assert_eq!(drain(), ["reader 7", "client"]);
        log.push(format_args!("failed"));
        drop(log);
        assert_eq!(drain(), ["failed"]);
    }

    #[test]
    fn partial_record_and_missing_delimiter_roll_back_as_a_unit() {
        let mut log = logger::<9>();
        log.push(format_args!("one"));
        let word = "готов";
        log.push(format_args!("v={word}"));
        assert_eq!(drain(), ["one", "v=готов"]);
        log.push(format_args!("123456789"));
        assert_eq!(drain(), ["123456789"]);
        log.push(format_args!("ок"));
        log.push(format_args!(""));
        log.flush();
        assert_eq!(drain(), ["ок", ""]);
    }

    #[test]
    fn zero_capacity_is_synchronous() {
        let mut log = logger::<0>();
        log.push(format_args!("unchanged"));
        assert_eq!(drain(), ["unchanged"]);
        drop(log);
        assert!(drain().is_empty());
    }
}
