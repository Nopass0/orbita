//! Recent completed descriptor operations on the primary leader. Keep
//! no descriptor number, name, pointer, position, count or payload. This
//! observation never resolves, opens, promotes or reads a file itself.
use super::{Target, package::Probe};
use crate::runtime::{Machine, console::Channel};
use alloc::string::String;
use core::fmt::Write;

#[derive(Clone, Copy, Debug)]
enum Op {
    Open,
    Seek,
    Read,
    Pread,
    Write,
    Map,
}

#[derive(Clone, Copy, Debug)]
enum Scope {
    Error,
    Terminal,
    Output,
    Pipe,
    Event,
    Library,
    Image,
    Resource,
    Other,
}

#[derive(Clone, Copy, Debug)]
enum Outcome {
    Done,
    Start,
    Later,
    Empty,
    Full,
    Short,
    Eof,
}

#[derive(Clone, Copy)]
struct Entry {
    op: Op,
    scope: Scope,
    outcome: Outcome,
    package: Option<Probe>,
}

// Age entries on every dispatched leader call, even unrelated ones. Do
// not retain an old open across an exec or a long unrelated workload.
#[derive(Default)]
pub(in crate::runtime::tail) struct Stream {
    recent: [Option<Entry>; 16],
    next: usize,
}

impl Machine<'_> {
    pub(in crate::runtime) fn record_completion(
        &mut self,
        nr: u64,
        args: &[u64; 6],
        result: Result<u64, i32>,
    ) {
        self.record_call(nr, result.err());
        if matches!(nr, 1 | 20) && let Some(capture) = &mut self.capture {
            capture.finish_write(self.family.pid(), self.tid, nr, result);
        }
        if self.family.pid() != 1 || self.tid != self.family.local_pid() {
            return;
        }
        if matches!(nr, 59 | 322) && result.is_ok() {
            self.tail.stream = Stream::default();
            return;
        }
        let entry = self.stream_entry(nr, args, result, option_env!("ORBITA_TRACE_PACKAGE"));
        let stream = &mut self.tail.stream;
        stream.recent[stream.next] = entry;
        stream.next = (stream.next + 1) % stream.recent.len();
    }

    fn stream_entry(
        &self,
        nr: u64,
        args: &[u64; 6],
        result: Result<u64, i32>,
        index: Option<&str>,
    ) -> Option<Entry> {
        // Never inspect a descriptor on failures, including calls the
        // syscall filter refused before reaching the operation itself.
        let done = result.ok()?;
        let (op, fd) = match nr {
            0 => (Op::Read, args[0] as i32),
            17 => (Op::Pread, args[0] as i32),
            1 => (Op::Write, args[0] as i32),
            2 | 257 => (Op::Open, i32::try_from(done).ok()?),
            8 => (Op::Seek, args[0] as i32),
            9 if args[3] & 0x20 == 0 => (Op::Map, args[4] as i32),
            _ => return None,
        };
        let outcome = match (op, done) {
            (Op::Open | Op::Map, _) => Outcome::Done,
            (Op::Seek, 0) => Outcome::Start,
            (Op::Seek, _) => Outcome::Later,
            (_, 0) if args[2] == 0 => Outcome::Empty,
            (Op::Read | Op::Pread, 0) => Outcome::Eof,
            (_, n) if n == args[2] => Outcome::Full,
            _ => Outcome::Short,
        };
        let mut package = None;
        let scope = if self.events.is_pipe(fd) {
            Scope::Pipe
        } else if self.events.has(fd) {
            Scope::Event
        } else if let Some(desc) = self.fds.get(&fd) {
            match desc.channel {
                Some(Channel::Error) => Scope::Error,
                Some(Channel::Output) => Scope::Output,
                None if desc.path == "/dev/tty" => Scope::Terminal,
                None if desc.path.starts_with("/opt/") && self.fs.has_file(&desc.path) => {
                    // The existing private index resolves only fixed package
                    // ordinals. No fallback search for other library paths.
                    match Target::access(&desc.path, &self.fs) {
                        Target::ProgramPresent => {
                            package = Probe::classify(index, &desc.path, &self.fs);
                            Scope::Library
                        }
                        Target::Program => Scope::Image,
                        Target::ProgramData => Scope::Resource,
                        _ => Scope::Other,
                    }
                }
                None => Scope::Other,
            }
        } else {
            Scope::Other
        };
        Some(Entry {
            op,
            scope,
            outcome,
            package,
        })
    }

    pub(in crate::runtime) fn append_primary_io(&self, text: &mut String) {
        let stream = &self.tail.stream;
        let (head, tail) = stream.recent.split_at(stream.next);
        // Emit at most the latest six operations in chronological order.
        let entries = tail.iter().chain(head).flatten();
        let skip = entries.clone().count().saturating_sub(6);
        text.push_str(" main_io=");
        let mut empty = true;
        for e in entries.skip(skip) {
            if !empty {
                text.push(',');
            }
            empty = false;
            let _ = write!(text, "{:?}/{:?}/{:?}", e.op, e.scope, e.outcome);
            if let Some(slot) = e.package {
                let _ = write!(text, "@{slot}");
            }
        }
        if empty {
            text.push_str("none");
        }
        let (action, state) = self.trap_status();
        let _ = write!(text, " sigtrap={action}/{state}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;
    use crate::runtime::{Registers, Store, console::Capture};

    const LIB: &str = "/opt/example/widgets/widget.so";
    const INDEX: &str = "/opt/example/client:liba.so:widgets/widget.so";

    fn store() -> Store {
        let mut fs = Store::new();
        fs.links
            .insert("/proc/self/exe".into(), "/opt/example/client".into());
        fs.insert(LIB, b"private".to_vec());
        fs.modes.insert(LIB.into(), 0o444);
        fs
    }

    fn call(m: &mut Machine<'_>, nr: u64, args: [u64; 6]) -> Result<u64, i32> {
        let mut r = Registers {
            rax: nr,
            ..Registers::default()
        };
        let result = m.dispatch(&mut r, args).unwrap();
        m.record_completion(nr, &args, result);
        result
    }

    #[test]
    fn completed_library_transfer_and_error_channel_follow_the_actual_handles() {
        let mut fs = store();
        let mut m = Machine::new(&mut fs, false);
        Capture::watch_window(&mut m);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, format!("{LIB}\0").as_bytes()).unwrap();
        let args = [(-100i64) as u64, p, 0, 0, 0, 0];
        let fd = call(&mut m, 257, args).unwrap();
        let sample = m.stream_entry(257, &args, Ok(fd), Some(INDEX)).unwrap();
        assert_eq!(sample.package.unwrap().to_string(), "2/Indexed");
        assert!(m.stream_entry(257, &args, Err(13), Some(INDEX)).is_none());
        assert_eq!(call(&mut m, 8, [fd, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 0, [fd, p + 256, 7, 0, 0, 0]), Ok(7));
        assert_eq!(m.vm.read(p + 256, 7).unwrap(), b"private");
        assert_eq!(call(&mut m, 3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 33, [2, fd, 0, 0, 0, 0]), Ok(fd));
        assert_eq!(call(&mut m, 1, [fd, p + 256, 7, 0, 0, 0]), Ok(7));
        let fault = m.resume_failure(true);
        for label in [
            "Open/Library/Done",
            "Seek/Library/Start",
            "Read/Library/Full",
            "Write/Error/Full sigtrap=Default/Unblocked",
        ] {
            assert!(fault.contains(label), "{fault}");
        }
        assert!(!m.resume_failure(false).contains("main_io="));
        for private in ["private", "example", "widget", "client", "opt/", "0x"] {
            assert!(!fault.contains(private));
        }
        assert_eq!(m.resume_failure(true), fault);
        assert_eq!(m.fs.permissions(LIB), Some(0o444));
        assert_eq!(call(&mut m, 21, [p, 1, 0, 0, 0, 0]), Err(13));
    }

    #[test]
    fn short_reads_eof_and_signal_status_are_distinct_and_age_out() {
        let mut fs = store();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, format!("{LIB}\0").as_bytes()).unwrap();
        let fd = call(&mut m, 2, [p, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(call(&mut m, 8, [fd, 3, 0, 0, 0, 0]), Ok(3));
        assert_eq!(call(&mut m, 0, [fd, p + 256, 8, 0, 0, 0]), Ok(4));
        assert_eq!(call(&mut m, 0, [fd, p + 256, 8, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 0, [fd, p + 256, 0, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 17, [fd, p + 256, 2, 0, 0, 0]), Ok(2));
        m.vm.put(p + 128, 1).unwrap();
        assert_eq!(call(&mut m, 13, [5, p + 128, 0, 8, 0, 0]), Ok(0));
        m.vm.put(p + 32, 1 << 4).unwrap();
        assert_eq!(call(&mut m, 14, [0, p + 32, 0, 8, 0, 0]), Ok(0));
        let fault = m.resume_failure(true);
        for label in [
            "Seek/Library/Later",
            "Read/Library/Short",
            "Read/Library/Eof",
            "Read/Library/Empty",
            "Pread/Library/Full",
            "sigtrap=Ignored/Blocked",
        ] {
            assert!(fault.contains(label), "{fault}");
        }
        m.vm.put(p + 128, 0x123456).unwrap();
        assert_eq!(call(&mut m, 13, [5, p + 128, 0, 8, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 14, [1, p + 32, 0, 8, 0, 0]), Ok(0));
        for _ in 0..16 {
            assert!(call(&mut m, 39, [0; 6]).is_ok());
        }
        let fault = m.resume_failure(true);
        assert!(fault.ends_with(" main_io=none sigtrap=Handler/Unblocked"));
        assert!(!fault.contains("123456") && !fault.contains("1193046"));
    }

    #[test]
    fn failed_dispatch_and_other_tasks_cannot_attribute_descriptor_activity_to_the_leader() {
        let mut fs = store();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(call(&mut m, 0, [u64::MAX, p, 1, 0, 0, 0]), Err(9));
        for _ in 0..9 {
            assert_eq!(call(&mut m, 1, [1, p, 0, 0, 0, 0]), Ok(0));
        }
        let sample = m.resume_failure(true);
        assert_eq!(sample.matches("Write/Terminal/Empty").count(), 6);
        let mut r = Registers::default();
        m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
        m.yield_thread();
        m.rotate(&mut r, false).unwrap();
        assert_ne!(m.tid, m.family.local_pid());
        Capture::watch_window(&mut m);
        assert_eq!(call(&mut m, 1, [2, p, 1, 0, 0, 0]), Ok(1));
        assert!(!m.resume_failure(true).contains("main_io="));
        m.yield_thread();
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.tid, m.family.local_pid());
        let sample = m.resume_failure(true);
        assert!(!sample.contains("Write/Error"));
        assert_eq!(sample.matches("Write/Terminal/Empty").count(), 6);
        m.record_completion(59, &[0; 6], Ok(0));
        assert!(m.resume_failure(true).contains("main_io=none "));
    }
}
