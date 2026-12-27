//! Foreground dynamic commands on a private root, with no display, TCP,
//! notification channel or path to the host filesystem. Terminal writes
//! use the original open file description, including after dup or fork.
use super::{Machine, Store, environment, metrics};
use crate::{
    prelude::*,
    time::{Duration, Instant},
};
use alloc::sync::Arc;

const OUTPUT: usize = 1 << 20;
const ARG_BYTES: usize = 32 << 10;

#[derive(Clone, Copy)]
pub(super) enum Channel {
    Output,
    Error,
}

#[derive(Default)]
pub(super) struct Capture {
    out: Vec<u8>,
    err: Vec<u8>,
    overflow: bool,
}

impl Capture {
    pub(super) fn write(&mut self, channel: Channel, data: &[u8]) -> Result<u64, i32> {
        if data.len() > OUTPUT - self.out.len() - self.err.len() {
            self.overflow = true;
            return Err(27);
        }
        let target = match channel {
            Channel::Output => &mut self.out,
            Channel::Error => &mut self.err,
        };
        target.try_reserve(data.len()).map_err(|_| 12)?;
        target.extend_from_slice(data);
        Ok(data.len() as u64)
    }
}

/// Completed user command. No pages, descriptor state or service grants
/// survive this boundary. Binary output and diagnostics remain separate.
pub struct Output {
    /// Exit status of the original process.
    pub status: i32,
    /// Bytes written to the original standard output stream.
    pub stdout: Vec<u8>,
    /// Bytes written to the original standard error stream.
    pub stderr: Vec<u8>,
    /// Number of real user-mode system call stops.
    pub calls: u64,
    /// Unsupported system calls observed across all threads.
    pub enosys: u64,
    /// Bounded histogram of unimplemented public numbers. No arguments.
    pub missing: [(u16, u64); 16],
    /// Times the CPU interrupted the command.
    pub timers: u64,
}

fn capture(machine: &mut Machine<'_>) {
    machine.capture = Some(Capture::default());
    machine.fds.get_mut(&1).expect("initial stdout").channel = Some(Channel::Output);
    machine.fds.get_mut(&2).expect("initial stderr").channel = Some(Channel::Error);
    machine.metrics = Some(Box::<metrics::Counters>::default());
}

fn argv(path: String, args: &[String]) -> Result<Vec<String>, &'static str> {
    let mut total = 0usize;
    for arg in core::iter::once(&path).chain(args) {
        if arg.contains('\0') || arg.len() >= ARG_BYTES - total {
            return Err("invalid or oversized command arguments");
        }
        total += arg.len() + 1;
    }
    let mut result = Vec::new();
    result
        .try_reserve_exact(args.len() + 1)
        .map_err(|_| "argument allocation failed")?;
    result.push(path);
    result.extend_from_slice(args);
    Ok(result)
}

/// Execute a verified v5 image. The caller must own a private, preemptible
/// address space for the whole call and set a finite foreground budget.
/// The application sees only standard, kernel-selected environment entries.
pub fn run(volume: Arc<Vec<u8>>, args: &[String], budget_ms: u64) -> Result<Output, String> {
    if budget_ms == 0 || budget_ms > 60_000 {
        return Err("invalid foreground time limit".into());
    }
    let until = Instant::now() + Duration::from_millis(budget_ms);
    let (mut fs, path) = Store::from_command(volume)?;
    let args = argv(path, args)?;
    let mut env = environment(&mut fs);
    env.push("LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu".into());
    let mut machine = Machine::new(&mut fs, false);
    capture(&mut machine);
    machine.expires = Some(until);
    let mut regs = machine.load(&args, &env)?;
    let status = loop {
        if Instant::now() >= until {
            return Err("command execution deadline exceeded".into());
        }
        if let Some(status) = machine.resume(&mut regs)? {
            break status;
        }
        if machine.scheduler_parked {
            core::hint::spin_loop();
        }
    };
    let data = machine.capture.take().ok_or("lost command streams")?;
    if data.overflow {
        return Err("command output limit exceeded".into());
    }
    let counts = machine.metrics.take().ok_or("lost command counters")?;
    if counts.calls == 0 {
        return Err("no user command executed".into());
    }
    Ok(Output {
        status,
        stdout: data.out,
        stderr: data.err,
        calls: counts.calls,
        enosys: counts.unsupported,
        missing: counts.missing,
        timers: counts.timers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::MAP_BASE;

    #[test]
    fn streams_are_binary_independent_and_survive_dup2_and_close() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        capture(&mut m);
        assert!(m.display.is_none() && m.notices.is_none() && m.dial.is_none());
        let p = MAP_BASE;
        m.vm.map(p, 4096, 3).unwrap();
        m.vm.write(p, b"a\0b!").unwrap();
        assert_eq!(m.files(1, [1, p, 3, 0, 0, 0]), Ok(3));
        assert_eq!(m.files(1, [2, p + 3, 1, 0, 0, 0]), Ok(1));
        assert_eq!(m.files(33, [2, 1, 0, 0, 0, 0]), Ok(1));
        assert_eq!(m.files(3, [2, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(1, [1, p + 2, 1, 0, 0, 0]), Ok(1));
        assert_eq!(m.files(1, [2, p, 1, 0, 0, 0]), Err(9));
        assert_eq!(m.files(0, [0, p, 64, 0, 0, 0]), Ok(0));
        let data = m.capture.unwrap();
        assert_eq!(data.out, b"a\0b");
        assert_eq!(data.err, b"!b");
        assert!(m.output.is_empty());
    }

    #[test]
    fn one_budget_for_both_streams_with_no_partial_or_successful_truncation() {
        let mut sink = Capture::default();
        sink.write(Channel::Error, &vec![0; OUTPUT - 1]).unwrap();
        assert_eq!(sink.write(Channel::Output, b"ab"), Err(27));
        assert!(sink.out.is_empty());
        assert_eq!(sink.write(Channel::Output, b"x"), Ok(1));
        assert!(sink.overflow);
        assert_eq!(sink.write(Channel::Error, b""), Ok(0));
    }

    #[test]
    fn no_retokenization_or_hidden_environment_in_command_arguments() {
        let args = ["a b".into(), "".into(), "$PATH".into(), ";".into()];
        let list = argv("/usr/bin/a".into(), &args).unwrap();
        assert_eq!(&list[1..], &args);
        assert!(argv("x".into(), &["ab\0c".into()]).is_err());
        assert!(argv("x".into(), &["x".repeat(ARG_BYTES - 2)]).is_err());
        assert!(argv("x".into(), &["x".repeat(ARG_BYTES - 3)]).is_ok());
    }
}
