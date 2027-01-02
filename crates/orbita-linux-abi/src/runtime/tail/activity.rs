//! Keep the last few calls of each child independent of the global ring.
//! On a fault, freeze the first two histories before the owner is reaped.
use super::{Call, History, Recent, Tail};
use crate::prelude::*;
use crate::runtime::process::pids::Scope;
use core::fmt::Write;

#[derive(Clone, Copy, Default)]
pub(in crate::runtime) struct Activity {
    calls: Recent<10>,
    errors: Recent<4>,
    seen: u32,
    leader: u32,
}

#[cfg(feature = "source-outcome")]
#[derive(Clone, Copy)]
pub(in crate::runtime) struct Ended {
    calls: Recent<4>,
    errors: Recent<2>,
    target: u8,
}

#[cfg(feature = "source-outcome")]
#[derive(Clone, Copy)]
pub(super) struct Consumed {
    api: u8,
    copied: bool,
    exec: bool,
    status: i32,
    end: Ended,
}

#[cfg(feature = "source-outcome")]
impl core::fmt::Display for Consumed {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, " waited={}/{}/{}/{}/{} calls=", self.api, u8::from(self.copied),
            u8::from(self.exec), self.status, self.end.target)?;
        self.end.calls.numbers(f, 4)?;
        f.write_str(" failed=")?;
        self.end.errors.numbers(f, 2)
    }
}

#[cfg(all(feature = "source-outcome", not(feature = "tools")))]
#[derive(Default)]
pub(in crate::runtime) struct Request {
    #[cfg(all(feature = "source-key-proof", feature = "source-origin",
              not(any(feature = "tools", target_os = "orbita"))))]
    pub(in crate::runtime) loaded_self_link: bool,
    target: u8,
    pub(super) consumed: Option<Consumed>,
}

#[cfg(all(feature = "source-outcome", not(feature = "tools")))]
impl Request {
    #[cfg(all(feature = "source-key-proof", feature = "source-origin",
              not(any(feature = "tools", target_os = "orbita"))))]
    pub(in crate::runtime) fn target(&self) -> u8 {
        self.target
    }

    // Classify only the request. Do not resolve it a second time, probe
    // availability, retain a path or assume the request actually succeeded.
    pub(in crate::runtime) fn record_exec(&mut self, path: &str, image: Option<&str>) {
        self.target = match path {
            "/proc/self/exe" => 1,
            p if Some(p) == image => 2,
            "/bin/sh" | "/bin/bash" | "/usr/bin/sh" => 3,
            p => match p.rsplit('/').next() {
                Some("chrome_crashpad_handler" | "crashpad_handler") => 4,
                Some("chrome-sandbox" | "chrome_sandbox" | "yandex_browser-sandbox") => 5,
                _ if p.starts_with('/') => 6,
                _ => 7,
            },
        };
    }

    // Deliberately drop any descendant's own wait record here. Space is
    // bounded independently of how many processes the program creates.
    pub(in crate::runtime) fn ended(&self, activity: &Activity) -> Ended {
        fn last<const N: usize, const M: usize>(ring: &Recent<N>) -> Recent<M> {
            let mut out = Recent::default();
            let (left, right) = ring.records.split_at(ring.next);
            for &item in right.iter().chain(left).skip(N.saturating_sub(M)) {
                if item.repeats != 0 {
                    out.push(item);
                }
            }
            out
        }
        Ended { calls: last(&activity.calls), errors: last(&activity.errors), target: self.target }
    }

    pub(in crate::runtime) fn consumed(&mut self, api: u8, copied: bool, exec: bool, status: i32, end: Ended) {
        self.consumed = Some(Consumed { api, copied, exec, status, end });
    }
}

impl Activity {
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    pub(in crate::runtime) fn startup(
        &self, f: &mut core::fmt::Formatter<'_>, files: &History,
    ) -> core::fmt::Result {
        write!(f, " seen={} leader={} recent=", self.seen, self.leader)?;
        self.calls.numbers(f, 6)?;
        f.write_str(" errors=")?;
        self.errors.numbers(f, 4)?;
        f.write_str(" files=")?;
        files.numbers(f, 4)
    }

    pub(in crate::runtime) fn progress(&self, text: &mut String, scope: Scope, primary: bool, init: bool) {
        if primary {
            text.push_str(" group=Primary");
        } else {
            let _ = write!(text, " group={:?}", Domain::new(scope, init));
        }
        let _ = write!(text, " calls={} main_calls={} recent", self.seen, self.leader);
        self.calls.append_last(text, 3);
        text.push_str(" errors");
        self.errors.append_last(text, 2);
    }

    // This is the history of the trapped group, including its siblings.
    // No register, pointer, file name or successful result is retained.
    pub(in crate::runtime) fn before_breakpoint(&self, text: &mut String) {
        text.push_str(" calls");
        self.calls.append(text);
        text.push_str(" errors");
        self.errors.append(text);
    }

    pub(in crate::runtime) fn push(&mut self, call: Call) {
        self.seen = self.seen.saturating_add(1);
        if matches!(call.role, b'M' | b'C') {
            self.leader = self.leader.saturating_add(1);
        }
        self.calls.push(call);
        if call.error != 0 {
            self.errors.push(call);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Domain {
    Outer,
    PrivateInit,
    Private,
    NestedInit,
    Nested,
}

impl Domain {
    pub(super) fn new(scope: Scope, init: bool) -> Self {
        match (scope == Scope::ROOT, scope.first_level(), init) {
            (true, _, _) => Self::Outer,
            (false, true, true) => Self::PrivateInit,
            (false, true, false) => Self::Private,
            (false, false, true) => Self::NestedInit,
            (false, false, false) => Self::Nested,
        }
    }
}

pub(super) struct Snapshot {
    files: History,
    activity: Activity,
    domain: Domain,
    threaded: bool,
}

#[cfg(feature = "source-outcome")]
impl Snapshot {
    pub(super) fn child_calls(&self) -> &Recent<10> { &self.activity.calls }

    pub(super) fn failure(&self) -> (&Recent<4>, &History) {
        (&self.activity.errors, &self.files)
    }
}

impl Tail {
    pub(in crate::runtime) fn record_fault(
        &mut self,
        files: History,
        activity: &Activity,
        scope: Scope,
        init: bool,
        threaded: bool,
    ) {
        let Some(slot) = self.snapshots.iter_mut().find(|entry| entry.is_none()) else {
            return;
        };
        self.child.get_or_insert(files);
        let domain = Domain::new(scope, init);
        *slot = Some(Snapshot {
            files,
            activity: *activity,
            domain,
            threaded,
        });
    }

    pub(in crate::runtime) fn child_report(&self) -> Option<String> {
        let mut text = self.child?.to_string();
        for (i, entry) in self.snapshots.iter().flatten().enumerate() {
            if i > 0 {
                let _ = write!(text, " second_lookups={}", entry.files);
            }
            let threads = if entry.threaded { "many" } else { "one" };
            let _ = write!(text, " domain={:?} threads={threads} calls", entry.domain);
            entry.activity.calls.append(&mut text);
            text.push_str(" errors");
            entry.activity.errors.append(&mut text);
        }
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{context::Registers, runtime::Machine, store::Store};

    #[test]
    fn snapshots_belong_to_the_faulted_process_only_and_are_bounded() {
        assert!(core::mem::size_of::<Activity>() <= 112);
        assert!(core::mem::size_of::<Snapshot>() <= 144);
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut regs = Registers::default();
        m.record_call(123, Some(7));
        assert!(m.tail.child_report().is_none());
        for (index, flags) in [17, 0x30000011, 17].into_iter().enumerate() {
            let id = m.fork_process(&regs, [flags, 0, 0, 0, 0, 0]).unwrap();
            m.rotate(&mut regs, false).unwrap();
            match index {
                0 => {
                    m.record_call(56, Some(11));
                    m.record_call(47, None);
                    m.family.probe_received(false, false, false, true);
                }
                1 => {
                    m.record_call(262, None);
                    m.record_call(262, None);
                    m.record_call(444, Some(38));
                }
                _ => m.record_call(59, Some(8)),
            }
            assert!(m.retire_faulted_child(&mut regs).unwrap());
            assert_eq!(m.wait4([id, 0, 0, 0, 0, 0]), Ok(id));
        }
        assert_eq!(
            m.tail.child_report().unwrap(),
            concat!(
                "none unix_control=Closed domain=Outer threads=one calls C56/11 C47 errors C56/11",
                " second_lookups=none domain=PrivateInit threads=one calls C262x2 C444/38 errors C444/38"
            )
        );
    }
}
