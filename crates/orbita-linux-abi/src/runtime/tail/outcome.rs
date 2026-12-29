//! Independent, bounded views over completed calls and resolved lookups.
//! This summary is never parsed out of client stderr or a formatted error.
use super::{History, Recent, Tail};
use core::fmt::{self, Write};

struct Outcome<'a>(&'a Tail, &'a History);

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
        self.1.numbers(f)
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
        assert_eq!(tail.outcome(&files).to_string(), "terminal=0 recent=- errors=- files=-");
        files.observe(Operation::Open, "/home/user/private-49177.conf");
        files.observe(Operation::Metadata, "/opt/example/locales/fr.pak");
        tail.push(257, true, true, Some(2));
        tail.push(257, true, true, Some(2));
        tail.push(u64::MAX, false, false, Some(49177));
        tail.terminal = 2;
        let report = tail.outcome(&files).to_string();
        assert!(report.starts_with("terminal=2 recent=1/257/2/2,4/512/255/1 errors=1/257/2/2,4/512/255/1 files=1/"));
        assert!(report.contains("/1,2/") && report.ends_with("/3"));
        assert!(!report.contains("private") && !report.contains("49177"));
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
        let names = text.split_once(" files=").unwrap().1.split(',').collect::<std::vec::Vec<_>>();
        assert_eq!(names.len(), 8);
        assert!(names[0].ends_with("/2") && names[7].ends_with("/4"));
        assert!(text.len() < 512);
    }
}
