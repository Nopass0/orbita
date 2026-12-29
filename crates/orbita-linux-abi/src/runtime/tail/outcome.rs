//! Independent, bounded views over completed calls and resolved lookups.
//! This summary is never parsed out of client stderr or a formatted error.
use super::{History, Recent, Tail};
use core::fmt::{self, Write};

struct Outcome<'a>(&'a Tail, &'a History);

#[derive(Default)]
pub(super) struct Launch {
    missing: Option<[u16; 3]>,
    child: Option<[u8; 9]>,
    main: Option<[u8; 9]>,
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
        [kind, access, target, stack]: [u8; 4], [level, domain, reason]: [u8; 3],
    ) {
        let row = if primary { &mut self.launch.main } else { &mut self.launch.child };
        // A confirmed sentinel can lack a hardware observation. Never
        // guess a vector or conflate a primary denial with a #PF.
        let kind = if kind == 0 { 8 } else { kind };
        row.get_or_insert([
            role(primary, leader), phase, kind, access, target, stack, level, domain, reason,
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
    fn numbers(&self, f: &mut fmt::Formatter<'_>, limit: usize) -> fmt::Result {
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

impl fmt::Display for Outcome<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "terminal={} recent=", self.0.terminal)?;
        self.0.calls.numbers(f, 12)?;
        f.write_str(" errors=")?;
        self.0.errors.numbers(f, 8)?;
        f.write_str(" files=")?;
        self.1.numbers(f)?;
        let launch = &self.0.launch;
        field(f, "missing", &launch.missing)?;
        field(f, "child_fault", &launch.child)?;
        field(f, "main_fault", &launch.main)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::tail::Operation;
    use alloc::string::ToString;

    #[test]
    fn neither_unknown_calls_nor_user_paths_reach_the_report() {
        let mut tail = Tail::default();
        let mut files = History::default();
        assert_eq!(tail.outcome(&files).to_string(), "terminal=0 recent=- errors=- files=- missing=- child_fault=- main_fault=-");
        files.observe(Operation::Open, "/home/user/private-49177.conf");
        files.observe(Operation::Metadata, "/opt/example/locales/fr.pak");
        tail.push(257, true, true, Some(2));
        tail.push(257, true, true, Some(2));
        tail.push(u64::MAX, false, false, Some(49177));
        tail.terminal = 2;
        let report = tail.outcome(&files).to_string();
        assert!(report.starts_with("terminal=2 recent=1/257/2/2,4/512/255/1 errors=1/257/2/2,4/512/255/1 files=1/"));
        assert!(report.contains("/1,2/") && report.ends_with("/3 missing=- child_fault=- main_fault=-"));
        assert!(!report.contains("private") && !report.contains("49177"));
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn first_unsupported_and_each_fault_owner_survive_independent_rotation() {
        let files = History::default();
        let mut tail = Tail::default();
        tail.first_missing(444, false, true, 1);
        tail.first_missing(101, true, false, 2);
        tail.first_fault(false, false, 1, [4, 2, 1, 5], [0; 3]);
        tail.first_fault(false, true, 2, [1, 0, 0, 5], [1, 1, 1]);
        for n in 0..70 {
            tail.push(n, true, true, Some(2));
        }
        tail.first_fault(true, true, 3, [2, 0, 0, 5], [1, 4, 3]);
        tail.terminal = 2;
        let text = tail.outcome(&files).to_string();
        assert!(text.ends_with(" missing=3/444/1 child_fault=4/1/4/2/1/5/0/0/0 main_fault=1/3/2/0/0/5/1/4/3"));

        let mut other = Tail::default();
        other.first_missing(u64::MAX, true, true, 1);
        other.first_fault(true, false, 1, [0; 4], [0; 3]);
        let text = other.outcome(&files).to_string();
        assert!(text.ends_with(" missing=1/512/1 child_fault=- main_fault=2/1/8/0/0/0/0/0/0"));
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
