//! Independent, bounded views over completed calls and resolved lookups.
//! This summary is never parsed out of client stderr or a formatted error.
use super::{History, Recent, Tail};
use core::fmt::{self, Write};

struct Outcome<'a>(&'a Tail, &'a History);

#[derive(Default)]
pub(super) struct Launch {
    waited: Option<super::activity::Consumed>,
    missing: Option<[u16; 3]>,
    child: Option<[u8; 10]>,
    main: Option<[u8; 10]>,
}

#[cfg(not(feature = "tools"))]
fn role(primary: bool, leader: bool) -> u8 {
    1 + 2 * u8::from(!primary) + u8::from(!leader)
}

#[cfg(not(feature = "tools"))]
impl Tail {
    pub(in crate::runtime) fn first_missing(&mut self, nr: u64, primary: bool, leader: bool, phase: u8) {
        self.launch.missing.get_or_insert([
            role(primary, leader).into(), nr.min(512) as u16, phase.into(),
        ]);
    }

    pub(in crate::runtime) fn first_fault(
        &mut self, primary: bool, leader: bool, phase: u8,
        [kind, access, target, stack]: [u8; 4], [level, domain, reason, topic]: [u8; 4],
    ) {
        let row = if primary { &mut self.launch.main } else { &mut self.launch.child };
        // A confirmed sentinel can lack a hardware observation. Never
        // guess a vector or conflate a primary denial with a #PF.
        let kind = if kind == 0 { 8 } else { kind };
        row.get_or_insert([
            role(primary, leader), phase, kind, access, target, stack, level, domain, reason, topic,
        ]);
    }
}

fn field<T: fmt::Display, const N: usize>(
    f: &mut fmt::Formatter<'_>, name: &str, row: &Option<[T; N]>,
) -> fmt::Result {
    write!(f, " {name}=")?;
    let Some(values) = row else { return f.write_char('-') };
    for (i, n) in values.iter().enumerate() {
        if i != 0 { f.write_char('/')?; }
        write!(f, "{n}")?;
    }
    Ok(())
}

impl Tail {
    pub(in crate::runtime) fn outcome<'a>(&'a self, history: &'a History) -> impl fmt::Display + 'a {
        Outcome(self, history)
    }
}

impl<const N: usize> Recent<N> {
    pub(super) fn numbers(&self, f: &mut fmt::Formatter<'_>, limit: usize) -> fmt::Result {
        let mut separator = "";
        let (a, b) = self.records.split_at(self.next);
        for c in b.iter().chain(a).skip(N.saturating_sub(limit)).filter(|c| c.repeats != 0) {
            let role = match c.role {
                b'M' => 1, b'W' => 2, b'C' => 3, b'T' => 4, _ => 0,
            };
            write!(f, "{separator}{role}/{}/{}/{}", c.number.min(512), c.error, c.repeats)?;
            separator = ",";
        }
        if separator.is_empty() { f.write_char('-')?; }
        Ok(())
    }
}

#[cfg(any(feature = "source-child-proof", feature = "source-origin"))]
impl<const N: usize> Recent<N> {
    #[cfg(feature = "source-child-proof")]
    fn protection_code(&self) -> u8 {
        self.visible_protection(2, None)
    }

    // Only the latest mprotect denial in the serialized ring is eligible.
    // An unknown policy on that row must not inherit a previous reason.
    fn visible_protection(&self, limit: usize, role: Option<u8>) -> u8 {
        use crate::memory::ProtectionDenial::*;
        let (a, b) = self.records.split_at(self.next);
        let last = b.iter().chain(a).rev().take(limit)
            .find(|c| c.repeats != 0 && c.number == 10 && c.error == 13
                && role.is_none_or(|r| r == c.role));
        match last.and_then(|c| c.protection) {
            Some(WritableCode) => 1,
            Some(NoExec) => 2,
            Some(SharedCeiling) => 3,
            Some(ReadOnly) => 4,
            Some(Filter) => 5,
            None => 0,
        }
    }
}

/// A separate, bounded record avoids truncating the original crash line.
/// Freeze both histories at the first fault, before any parent wait or I/O.
struct Child<'a>(&'a super::activity::Snapshot, Option<&'a super::activity::Consumed>);

impl Tail {
    #[cfg(not(feature = "tools"))]
    pub(in crate::runtime) fn freeze_wait(&mut self, request: &super::Request) {
        if self.snapshots[0].is_none() {
            self.launch.waited = request.consumed;
        }
    }

    pub(in crate::runtime) fn child_outcome(&self) -> Option<impl fmt::Display + '_> {
        self.launch.child?;
        let snapshot = self.snapshots[0].as_ref()?;
        Some(Child(snapshot, self.launch.waited.as_ref()))
    }
}

/// Unlike a failed launch, the app may keep running after a tab goes
/// away. Restrict this receipt to the first stopped group's frozen data.
#[cfg(feature = "source-child-proof")]
struct PresentedChild<'a>([u8; 10], Child<'a>);

#[cfg(feature = "source-child-proof")]
impl Tail {
    pub(in crate::runtime) fn presented_child(&self) -> Option<impl fmt::Display + '_> {
        let snapshot = self.snapshots[0].as_ref()?;
        Some(PresentedChild(
            self.launch.child?,
            Child(snapshot, self.launch.waited.as_ref()),
        ))
    }
}

#[cfg(feature = "source-child-proof")]
impl fmt::Display for PresentedChild<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        field(f, "fault", &Some(self.0))?;
        let Child(snapshot, _) = &self.1;
        let (errors, files) = snapshot.failure();
        f.write_str(" ce=")?;
        errors.numbers(f, 2)?;
        f.write_str(" cf=")?;
        files.numbers(f, 2)?;
        write!(f, " cp={} {}", errors.protection_code(), self.1)
    }
}

impl fmt::Display for Child<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("recent=")?;
        self.0.child_calls().numbers(f, 10)?;
        f.write_str(" proc=")?;
        self.0.failure().1.proc_kinds(f)?;
        if let Some(waited) = self.1 {
            write!(f, "{waited}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Outcome<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "terminal={} recent=", self.0.terminal)?;
        self.0.calls.numbers(f, 12)?;
        f.write_str(" errors=")?;
        self.0.errors.numbers(f, 8)?;
        f.write_str(" files=")?;
        self.1.numbers(f, 8)?;
        let launch = &self.0.launch;
        field(f, "missing", &launch.missing)?;
        field(f, "child_fault", &launch.child)?;
        field(f, "main_fault", &launch.main)?;
        // The parent can continue for many turns after a child faults.
        // Read only the first frozen group's own rings, in chronological
        // order. Their rows need not identify the same member thread.
        if launch.child.is_some() && let Some(snapshot) = &self.0.snapshots[0] {
            let (errors, files) = snapshot.failure();
            f.write_str(" ce=")?;
            errors.numbers(f, 2)?;
            f.write_str(" cf=")?;
            files.numbers(f, 2)?;
        } else {
            f.write_str(" ce=- cf=-")?;
        }
        #[cfg(feature = "source-origin")]
        {
            // Report the primary leader independently of frozen child rows.
            let code = self.0.errors.visible_protection(8, Some(b'M'));
            if code != 0 { write!(f, " mp={code}")?; }
        }
        #[cfg(all(feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
        self.0.origin.write(f)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::tail::Operation;
    use alloc::string::ToString;

    #[cfg(feature = "source-child-proof")]
    #[test]
    fn policy_reason_is_bound_to_the_latest_visible_child_denial() {
        use crate::memory::ProtectionDenial::*;
        use crate::runtime::tail::Call;
        let mut errors = Recent::<4>::default();
        let mut denied = Call { number: 10, error: 13, role: b'C', repeats: 1, protection: None };
        assert_eq!(errors.protection_code(), 0);
        for (i, reason) in [WritableCode, NoExec, SharedCeiling, ReadOnly, Filter].iter().enumerate() {
            denied.protection = Some(*reason);
            errors.push(denied);
            assert_eq!(errors.protection_code(), i as u8 + 1);
        }
        errors.push(Call { protection: None, ..denied });
        assert_eq!(errors.protection_code(), 0);
        errors.push(denied);
        errors.push(Call { number: 9, ..denied });
        assert_eq!(errors.protection_code(), 5);
        errors.push(Call { error: 22, ..denied });
        assert_eq!(errors.protection_code(), 0);
    }

    #[cfg(feature = "source-origin")]
    #[test]
    fn primary_policy_uses_only_the_last_visible_main_denial() {
        use crate::memory::ProtectionDenial::*;
        let files = History::default();
        let mut tail = Tail::default();
        for (i, why) in [WritableCode, NoExec, SharedCeiling, ReadOnly, Filter].into_iter().enumerate() {
            tail.protection = Some(why);
            tail.push(10, true, true, Some(13));
            for (leader, primary) in [(false, true), (true, false), (false, false)] {
                tail.protection = Some(Filter);
                tail.push(10, leader, primary, Some(13));
            }
            assert!(tail.outcome(&files).to_string().ends_with(&alloc::format!(" mp={}", i + 1)));
            tail.push(10, true, true, Some(13));
            assert!(!tail.outcome(&files).to_string().contains(" mp="));
        }
        tail.protection = Some(WritableCode);
        tail.push(10, true, true, Some(13));
        for n in 40..47 { tail.push(n, true, true, Some(2)); }
        assert!(tail.outcome(&files).to_string().ends_with(" mp=1"));
        tail.push(47, true, true, Some(2));
        assert!(!tail.outcome(&files).to_string().contains(" mp="));
    }

    #[test]
    fn neither_unknown_calls_nor_user_paths_reach_the_report() {
        let mut tail = Tail::default();
        let mut files = History::default();
        assert_eq!(tail.outcome(&files).to_string(), "terminal=0 recent=- errors=- files=- missing=- child_fault=- main_fault=- ce=- cf=-");
        files.observe(Operation::Open, "/home/user/private-49177.conf");
        files.observe(Operation::Metadata, "/opt/example/locales/fr.pak");
        tail.push(257, true, true, Some(2));
        tail.push(257, true, true, Some(2));
        tail.push(u64::MAX, false, false, Some(49177));
        tail.terminal = 2;
        let report = tail.outcome(&files).to_string();
        assert!(report.starts_with("terminal=2 recent=1/257/2/2,4/512/255/1 errors=1/257/2/2,4/512/255/1 files=1/"));
        assert!(report.contains("/1,2/") && report.ends_with("/3 missing=- child_fault=- main_fault=- ce=- cf=-"));
        assert!(!report.contains("private") && !report.contains("49177"));
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn first_unsupported_and_each_fault_owner_survive_independent_rotation() {
        let files = History::default();
        let mut tail = Tail::default();
        tail.first_missing(444, false, true, 1);
        tail.first_missing(101, true, false, 2);
        tail.first_fault(false, false, 1, [4, 2, 1, 5], [0; 4]);
        tail.first_fault(false, true, 2, [1, 0, 0, 5], [1, 1, 1, 1]);
        for n in 0..70 {
            tail.push(n, true, true, Some(2));
        }
        tail.first_fault(true, true, 3, [2, 0, 0, 5], [1, 4, 3, 0]);
        tail.terminal = 2;
        let text = tail.outcome(&files).to_string();
        assert!(text.ends_with(" missing=3/444/1 child_fault=4/1/4/2/1/5/0/0/0/0 main_fault=1/3/2/0/0/5/1/4/3/0 ce=- cf=-"));

        let mut other = Tail::default();
        other.first_missing(u64::MAX, true, true, 1);
        other.first_fault(true, false, 1, [0; 4], [0; 4]);
        let text = other.outcome(&files).to_string();
        assert!(text.ends_with(" missing=1/512/1 child_fault=- main_fault=2/1/8/0/0/0/0/0/0/0 ce=- cf=-"));
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn nested_exec_probes_do_not_disclose_text_or_cross_the_first_fault_snapshot() {
        use crate::runtime::{process::pids::Scope, tail::Activity};
        use crate::runtime::tail::Request;
        assert!(core::mem::size_of::<Request>() <= 80);
        for (path, tag) in [
            ("/proc/self/exe", 1), ("/opt/private/app", 2), ("/bin/sh", 3),
            ("/opt/private/chrome_crashpad_handler", 4), ("chrome-sandbox", 5),
            ("/opt/private/secret", 6), ("secret", 7),
        ] {
            let mut tail = Tail::default();
            let mut child = Activity::default();
            let mut process = Activity::default();
            let mut request = Request::default();
            let mut nested = Request::default();
            request.record_exec(path, Some("/opt/private/app"));
            process.push(tail.push(59, true, false, Some(13)));
            process.push(tail.push(231, true, false, None));
            nested.consumed(2, true, false, 127 << 8, request.ended(&process));
            child.push(tail.push(247, true, false, None));
            tail.first_fault(false, true, 1, [2, 0, 0, 5], [1, 19, 1, 1]);
            tail.freeze_wait(&nested);
            tail.record_fault(History::default(), &child, Scope::ROOT, false, false);
            nested.consumed(1, true, true, 0, request.ended(&Activity::default()));
            tail.freeze_wait(&nested);
            let data = tail.child_outcome().unwrap().to_string();
            assert_eq!(data, alloc::format!(
                "recent=3/247/0/1 proc=- waited=2/1/0/32512/{tag} calls=3/59/13/1,3/231/0/1 failed=3/59/13/1"
            ));
            assert!(!data.contains(path));
            assert!(data.len() < 384);
        }
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn frozen_group_survives_a_second_fault_and_all_parent_ring_rotations() {
        use crate::runtime::{process::pids::Scope, tail::Activity};
        let mut tail = Tail::default();
        let mut first = Activity::default();
        let mut child = History::default();
        for nr in 0..12 {
            first.push(tail.push(nr, true, false, Some(22)));
            child.observe(Operation::Open, "/home/user/private-49177.conf");
        }
        first.push(tail.push(257, false, false, Some(2)));
        first.push(tail.push(59, true, false, Some(2)));
        first.push(tail.push(1, true, false, None));
        child.observe(Operation::Open, "/proc/self/status");
        child.observe(Operation::Metadata, "/home/user/private-49177.json");
        tail.first_fault(false, true, 1, [2, 0, 0, 5], [1, 19, 1, 1]);
        tail.record_fault(child, &first, Scope::ROOT, false, true);
        let mut next = Activity::default();
        next.push(tail.push(38, false, false, Some(22)));
        tail.first_fault(false, false, 1, [3, 0, 0, 5], [0; 4]);
        tail.record_fault(History::default(), &next, Scope::ROOT, false, false);
        for nr in 100..170 {
            tail.push(nr, true, true, Some(13));
        }
        let detail = tail.child_outcome().unwrap().to_string();
        assert!(detail.starts_with("recent=3/5/22/1,3/6/22/1,"));
        assert!(detail.ends_with("4/257/2/1,3/59/2/1,3/1/0/1 proc=1/0,1/0,1/0,1/0,1/0,1/0,1/5,2/0"));
        assert!(detail.len() < 200 && !detail.contains("49177"));
        assert!(Tail::default().child_outcome().is_none());
        let result = tail.outcome(&History::default()).to_string();
        assert!(result.ends_with(
            " child_fault=3/1/2/0/0/5/1/19/1/1 main_fault=- ce=4/257/2/1,3/59/2/1 cf=1/1/0,2/0/2"
        ), "{result}");
        #[cfg(feature = "source-child-proof")]
        {
            assert!(Tail::default().presented_child().is_none());
            assert_eq!(tail.presented_child().unwrap().to_string(), alloc::format!(
                " fault=3/1/2/0/0/5/1/19/1/1 ce=4/257/2/1,3/59/2/1 cf=1/1/0,2/0/2 cp=0 {detail}"
            ));
        }
        assert!(!result.contains("49177"));
        assert!(!result.contains("private"));
    }

    #[test]
    fn full_rings_use_the_last_complete_records_in_order() {
        let mut tail = Tail::default();
        let mut files = History::default();
        for nr in 1..=57 {
            tail.push(nr, false, true, Some(13));
            files.observe(Operation::Open, if nr % 2 == 0 { "/etc/x.json" } else { "/tmp/abc.dat" });
        }
        let text = tail.outcome(&files).to_string();
        assert!(text.starts_with("terminal=0 recent=2/46/13/1,"));
        assert!(text.contains(" errors=2/50/13/1,"));
        let names = text.split_once(" files=").unwrap().1.split(' ').next().unwrap()
            .split(',').collect::<std::vec::Vec<_>>();
        assert_eq!(names.len(), 8);
        assert!(names[0].ends_with("/2") && names[7].ends_with("/4"));
        assert!(text.len() < 512);
    }
}
