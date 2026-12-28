//! Opt-in failure diagnostics. No guest arguments, successful return values,
//! instruction pointers, process names or other application text are retained.
use crate::prelude::*;
use core::fmt::Write;

mod files;
pub(super) use files::{History, Operation};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Call {
    number: u16,
    error: u8,
    role: u8,
    repeats: u8,
}

struct Recent<const N: usize> {
    records: [Call; N],
    next: usize,
}

impl<const N: usize> Default for Recent<N> {
    fn default() -> Self {
        Self {
            records: [Call::default(); N],
            next: 0,
        }
    }
}

impl<const N: usize> Recent<N> {
    fn push(&mut self, call: Call) {
        let last = &mut self.records[(self.next + N - 1) % N];
        if last.repeats != 0
            && (last.number, last.error, last.role) == (call.number, call.error, call.role)
        {
            last.repeats = last.repeats.saturating_add(1);
        } else {
            self.records[self.next] = call;
            self.next = (self.next + 1) % N;
        }
    }

    fn append(&self, text: &mut String) {
        for call in self.records[self.next..]
            .iter()
            .chain(&self.records[..self.next])
        {
            if call.repeats == 0 {
                continue;
            }
            text.push(' ');
            text.push(char::from(call.role));
            if call.number == u16::MAX {
                text.push('?');
            } else {
                let _ = write!(text, "{}", call.number);
            }
            if call.error == u8::MAX {
                text.push_str("/?");
            } else if call.error != 0 {
                let _ = write!(text, "/{}", call.error);
            }
            if call.repeats > 1 {
                let _ = write!(text, "x{}", call.repeats);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Tail {
    calls: Recent<32>,
    errors: Recent<16>,
    pub(super) child: Option<History>,
}

impl Tail {
    pub(super) fn push(&mut self, nr: u64, leader: bool, primary: bool, error: Option<i32>) {
        let call = Call {
            number: if nr < 512 { nr as u16 } else { u16::MAX },
            error: match error {
                None => 0,
                Some(n @ 1..=133) => n as u8,
                _ => u8::MAX,
            },
            role: match (primary, leader) {
                (true, true) => b'M',
                (true, false) => b'W',
                (false, true) => b'C',
                (false, false) => b'T',
            },
            repeats: 1,
        };
        self.calls.push(call);
        if error.is_some() {
            self.errors.push(call);
        }
    }

    pub(super) fn failure(&self) -> String {
        let mut text = String::from("cannot resume calls");
        self.calls.append(&mut text);
        text.push_str(" errors");
        self.errors.append(&mut text);
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_survive_overflow_and_preserve_call_order_without_registers() {
        let mut tail = Tail::default();
        tail.push(444, true, true, Some(38));
        tail.push(257, false, false, Some(2));
        for n in 0..35 {
            tail.push(n, false, true, None);
        }
        let report = tail.failure();
        assert!(report.starts_with("cannot resume calls W3 W4 W5 "));
        assert!(report.ends_with(" W33 W34 errors M444/38 T257/2"));
        assert_eq!(report.matches(" W").count(), 32);
    }

    #[test]
    fn roles_errors_and_unknown_calls_are_bounded_and_do_not_encode_guest_values() {
        let mut tail = Tail::default();
        for _ in 0..300 {
            tail.push(9, true, false, Some(12));
        }
        tail.push(9, true, false, None);
        tail.push(9, false, false, None);
        tail.push(u64::MAX, false, true, Some(i32::MAX));
        assert_eq!(
            tail.failure(),
            "cannot resume calls C9/12x255 C9 T9 W?/? errors C9/12x255 W?/?"
        );
    }
}
