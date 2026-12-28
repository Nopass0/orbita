//! The Linux process sees its own runnable and parked threads. No entry
//! refers to another application's tasks or to the host operating system.
use super::Machine;

pub(super) const TASKS: &str = "/proc/self/task";

impl Machine<'_> {
    pub(super) fn is_directory(&self, name: &str) -> bool {
        if self.desktop_path(name) {
            return self.desktop_lookup(name, 0).is_ok_and(|m| m.is_directory());
        }
        self.fs.dirs.contains(name) || self.task_directory(name)
    }

    pub(super) fn task_directory(&self, name: &str) -> bool {
        let Some(raw) = name.strip_prefix("/proc/self/task/") else {
            return false;
        };
        // No alternate spellings, signs or further path components.
        if raw.starts_with('0') || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        raw.parse::<u32>().is_ok_and(|id| {
            let id = u64::from(id);
            id == self.tid || self.tasks.exists(id)
        })
    }

    pub(super) fn task_links(&self, name: &str, task: bool) -> Option<u64> {
        if name == TASKS {
            // The two directory links, the caller, and each sibling. Exited
            // threads are removed by the scheduler before the next syscall.
            Some(3 + self.tasks.siblings().len() as u64)
        } else {
            task.then_some(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(feature = "tools"))]
    use crate::prelude::*;
    use crate::{runtime::Registers, store::Store};

    fn list(m: &mut Machine<'_>, fd: u64, at: u64) -> Vec<String> {
        assert_eq!(m.files(8, [fd, 0, 0, 0, 0, 0]), Ok(0));
        let mut result = Vec::new();
        loop {
            // A 32-byte buffer forces one record per call, including dots.
            let len = m.files(217, [fd, at, 32, 0, 0, 0]).unwrap();
            if len == 0 {
                return result;
            }
            assert!(len <= 32);
            let mut row = [0; 32];
            m.vm.copy_out(at, &mut row).unwrap();
            assert_eq!(row[18], 4);
            result.push(m.vm.string(at + 19).unwrap());
        }
    }

    #[test]
    fn thread_count_membership_and_dirents_follow_rotation_and_exit() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut regs = Registers::default();
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        let at = p + 512;
        m.vm.write(p, b"/proc\0self/task/\0").unwrap();
        let root = m.files(2, [p, 65536, 0, 0, 0, 0]).unwrap();
        let tasks = m.files(257, [root, p + 6, 65536, 0, 0, 0]).unwrap();
        let links = |m: &mut Machine<'_>| {
            // Chromium uses fstatat(proc_fd, "self/task/", ..., 0).
            assert_eq!(m.files(262, [root, p + 6, at, 0, 0, 0]), Ok(0));
            let mut word = [0; 8];
            m.vm.copy_out(at + 16, &mut word).unwrap();
            u64::from_le_bytes(word)
        };
        assert_eq!(links(&mut m), 3);
        assert_eq!(list(&mut m, tasks, at), [".", "..", "1"]);
        let tid = m.thread(&regs, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
        m.vm.write(p + 128, format!("{tid}/\0").as_bytes()).unwrap();
        assert_eq!(links(&mut m), 4);
        assert_eq!(m.files(262, [tasks, p + 128, at, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(332, [root, p + 6, 0, 0x7ff, at, 0]), Ok(0));
        let mut word = [0; 4];
        m.vm.copy_out(at + 16, &mut word).unwrap();
        assert_eq!(u32::from_le_bytes(word), 4);
        let expected = [".", "..", "1", &tid.to_string()].map(String::from);
        assert_eq!(list(&mut m, tasks, at), expected);
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.tid, tid);
        assert_eq!(list(&mut m, tasks, at), expected);
        m.exit_thread(0);
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.tid, 1);
        assert_eq!(m.files(262, [tasks, p + 128, at, 0, 0, 0]), Err(2));
        assert_eq!(links(&mut m), 3);
        assert_eq!(list(&mut m, tasks, at), [".", "..", "1"]);
    }

    #[test]
    fn only_current_numeric_tids_are_visible_and_all_are_read_only() {
        let mut store = Store::new();
        store.links.insert("/tmp/current".into(), TASKS.into());
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let at = p + 512;
        m.vm.write(p, b"/tmp/current/1/\0").unwrap();
        let tid = m.files(2, [p, 65536, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(21, [p, 5, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(21, [p, 2, 0, 0, 0, 0]), Err(13));
        assert_eq!(m.files(2, [p, 1, 0, 0, 0, 0]), Err(21));
        assert_eq!(m.files(5, [tid, at, 0, 0, 0, 0]), Ok(0));
        let mut mode = [0; 4];
        m.vm.copy_out(at + 24, &mut mode).unwrap();
        assert_eq!(u32::from_le_bytes(mode), 0o40555);
        for invalid in ["0", "01", "+1", "-1", "1/mem", "99999", "4294967297"] {
            m.vm.write(p, format!("{TASKS}/{invalid}\0").as_bytes())
                .unwrap();
            assert_eq!(m.files(4, [p, at, 0, 0, 0, 0]), Err(2), "{invalid}");
            assert_eq!(m.files(2, [p, 65536, 0, 0, 0, 0]), Err(2), "{invalid}");
        }
    }
}
