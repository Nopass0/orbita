//! Opt-in failure diagnostics. No guest arguments, successful return values,
//! instruction pointers, process names or other application text are retained.
use crate::memory::ProtectionDenial;
use crate::prelude::*;
use core::fmt::Write;

#[cfg(feature = "source-outcome")]
mod outcome;
#[cfg(all(feature = "source-origin", feature = "source-outcome",
          not(any(feature = "tools", target_os = "orbita"))))]
mod origin;
#[cfg(all(feature = "source-key-proof", feature = "source-origin",
          not(any(feature = "tools", target_os = "orbita"))))]
mod advice;
#[cfg(all(feature = "source-key-proof", feature = "source-origin",
          not(any(feature = "tools", target_os = "orbita"))))]
mod forks;
#[cfg(all(feature = "source-key-proof", feature = "source-origin",
          not(any(feature = "tools", target_os = "orbita"))))]
mod probes;
mod activity;
pub(super) use activity::Activity;
#[cfg(all(feature = "source-outcome", not(feature = "tools")))]
pub(super) use activity::{Ended, Request};
mod files;
mod policy;
#[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
pub(super) mod tool_io;
pub(super) use files::{History, Operation, Pressure};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Call {
    number: u16,
    error: u8,
    role: u8,
    repeats: u8,
    protection: Option<ProtectionDenial>,
}

#[derive(Clone, Copy)]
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
            && last.protection == call.protection
        {
            last.repeats = last.repeats.saturating_add(1);
        } else {
            self.records[self.next] = call;
            self.next = (self.next + 1) % N;
        }
    }

    fn append(&self, text: &mut String) {
        self.append_last(text, N);
    }

    fn append_last(&self, text: &mut String, limit: usize) {
        for call in self.records[self.next..]
            .iter()
            .chain(&self.records[..self.next])
            .skip(N.saturating_sub(limit))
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
            if let Some(reason) = call.protection {
                let _ = write!(text, "({reason:?})");
            }
            if call.repeats > 1 {
                let _ = write!(text, "x{}", call.repeats);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Tail {
    #[cfg(feature = "source-outcome")]
    pub(super) terminal: u8,
    #[cfg(feature = "source-outcome")]
    launch: outcome::Launch,
    #[cfg(all(feature = "source-origin", feature = "source-outcome",
              not(any(feature = "tools", target_os = "orbita"))))]
    pub(super) origin: origin::Assets,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin",
              not(any(feature = "tools", target_os = "orbita"))))]
    pub(super) advice: advice::Advice,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin",
              not(any(feature = "tools", target_os = "orbita"))))]
    pub(super) forks: forks::Forks,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin",
              not(any(feature = "tools", target_os = "orbita"))))]
    pub(super) probes: probes::Probes,
    calls: Recent<32>,
    errors: Recent<16>,
    stream: files::Stream,
    pub(super) child: Option<History>,
    snapshots: [Option<activity::Snapshot>; 2],
    pub(super) protection: Option<ProtectionDenial>,
    pub(super) policy: policy::Policy,
}

impl Tail {
    pub(super) fn push(&mut self, nr: u64, leader: bool, primary: bool, error: Option<i32>) -> Call {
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
            protection: self.protection.take().filter(|_| nr == 10 && error == Some(13)),
        };
        self.calls.push(call);
        if error.is_some() {
            self.errors.push(call);
        }
        call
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

#[cfg(test)]
mod protection_tests {
    use super::*;
    use crate::{context::Registers, memory::PAGE, runtime::Machine, store::Store};

    #[test]
    fn denial_records_distinguish_policy_without_addresses_or_arguments() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
        m.vm.put(p, 123456789).unwrap();
        m.vm.noexec(p, PAGE).unwrap();
        for (prot, expected) in [(7, 13), (5, 13), (5, 13), (1, 0)] {
            let result = m.dispatch(&mut Registers { rax: 10, ..Default::default() },
                [p, PAGE, prot, 0, 0, 0]).unwrap();
            assert_eq!(result, if expected == 0 { Ok(0) } else { Err(expected) });
            m.tail.push(10, true, false, result.err());
        }
        assert_eq!(m.vm.word(p), Ok(123456789));
        assert_eq!(m.tail.failure(), concat!(
            "cannot resume calls C10/13(WritableCode) C10/13(NoExec)x2 C10 ",
            "errors C10/13(WritableCode) C10/13(NoExec)x2"
        ));
        assert_eq!(core::mem::size_of::<Call>(), 6);
    }
}
