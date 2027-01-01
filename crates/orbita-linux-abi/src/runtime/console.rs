//! Foreground dynamic commands on a private root, with no display, TCP,
//! notification channel or path to the host filesystem. Terminal writes
//! use the original open file description, including after dup or fork.
use super::{Machine, Store, environment, metrics};
use crate::{
    prelude::*,
    time::{Duration, Instant},
};
use alloc::sync::Arc;

#[cfg(all(feature = "source-dynamic", not(target_os = "orbita")))]
pub mod linked;
#[cfg(feature = "syscall-tail")]
mod recent;
#[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
mod plain;

const OUTPUT: usize = 1 << 20;
const WINDOW_TAIL: usize = 2048;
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
    window: bool,
    #[cfg(feature = "syscall-tail")]
    before_trap: bool,
    #[cfg(feature = "syscall-tail")]
    recent: recent::Recent,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
    pub(super) startup_messages: Option<[u32; 6]>,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
    plain: plain::Plain,
}

impl Capture {
    pub(super) fn watch_window(machine: &mut Machine<'_>) {
        machine.capture = Some(Self {
            window: true,
            #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
            startup_messages: machine.fs.pending.origin.as_ref().map(|_| [0; 6]),
            ..Self::default()
        });
        machine.fds.get_mut(&2).expect("initial stderr").channel = Some(Channel::Error);
    }

    // A crash handler can overwrite the entire window tail before the
    // process exits. Keep the already bounded bytes in place. Never retain
    // another copy, inspect a user pointer or publish them to the serial log.
    #[cfg(feature = "syscall-tail")]
    pub(super) fn before_breakpoint(&mut self) -> Option<&'static str> {
        if !self.window {
            return None;
        }
        self.before_trap = self.err.iter().any(|b| !b.is_ascii_whitespace());
        Some(if self.before_trap { "Before" } else { "Empty" })
    }

    pub(super) fn diagnostic(&self) -> Vec<String> {
        if !self.window {
            return Vec::new();
        }
        let text = String::from_utf8_lossy(&self.err);
        let mut lines: Vec<_> = text
            .lines()
            .rev()
            .map(|s| s.trim().chars()
                .filter(|&c| !c.is_control() && !matches!(c,
                    '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
                .take(240)
                .collect::<String>())
            .filter(|s| !s.is_empty())
            .take(8)
            .map(|s| format!("stderr  {s}"))
            .collect();
        lines.reverse();
        lines
    }

    pub(super) fn write(&mut self, channel: Channel, data: &[u8]) -> Result<u64, i32> {
        if self.window {
            // Diagnostics must not change a successful write into EFBIG.
            if matches!(channel, Channel::Error) {
                #[cfg(feature = "syscall-tail")]
                if self.before_trap {
                    return Ok(data.len() as u64);
                }
                #[cfg(feature = "syscall-tail")]
                self.recent.accept(data.len(), self.err.last().copied());
                let tail = &data[data.len().saturating_sub(WINDOW_TAIL)..];
                let excess = (self.err.len() + tail.len()).saturating_sub(WINDOW_TAIL);
                self.err.drain(..excess);
                if self.err.try_reserve_exact(tail.len()).is_ok() {
                    self.err.extend_from_slice(tail);
                } else {
                    #[cfg(feature = "syscall-tail")]
                    { self.recent = recent::Recent::default(); }
                }
            }
            return Ok(data.len() as u64);
        }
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
    /// Subset of calls completed in the current kernel entry.
    pub local: u64,
    /// Unsupported system calls observed across all threads.
    pub enosys: u64,
    /// Bounded histogram of unimplemented public numbers. No arguments.
    pub missing: [(u16, u64); 16],
    /// Times the CPU interrupted the command.
    pub timers: u64,
    /// Time spent checking the container, opening files and building the initial mappings.
    pub prepare_ms: u64,
    /// Time to prepare a private image with submillisecond resolution.
    pub prepare_us: u64,
    /// Demand totals across the entire command, including any children.
    #[cfg(all(feature = "command-pages", not(any(feature = "tools", target_os = "orbita"))))]
    pub command_pages: Option<crate::image::command::PageCounters>,
    /// Elapsed user command time including the linked libraries and any children.
    pub run_ms: u64,
}

fn capture(machine: &mut Machine<'_>, input: Option<Arc<Vec<u8>>>) {
    machine.fds.get_mut(&0).expect("initial stdin").input = input;
    machine.capture = Some(Capture::default());
    machine.fds.get_mut(&1).expect("initial stdout").channel = Some(Channel::Output);
    machine.fds.get_mut(&2).expect("initial stderr").channel = Some(Channel::Error);
    machine.metrics = Some(Box::<metrics::Counters>::default());
}

pub(super) fn argv(path: String, args: &[String]) -> Result<Vec<String>, &'static str> {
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

const MAX_FOREGROUND_MS: u64 = 60_000;

// Only the initial, bounded, kernel-side load qualifies. Subsequent
// execs, child tasks and blocking waits all share the original deadline.
fn deadline(opened: Instant, ready: Instant, budget_ms: u64) -> Result<Instant, &'static str> {
    let end = opened + Duration::from_millis(MAX_FOREGROUND_MS);
    if ready >= end {
        return Err("command preparation deadline exceeded");
    }
    Ok(end.min(ready + Duration::from_millis(budget_ms)))
}

/// Execute a verified v5 image. The caller must own a private, preemptible
/// address space for the whole call and set a finite foreground budget.
/// The application sees only standard, kernel-selected environment entries.
pub fn run(
    volume: Arc<Vec<u8>>, args: &[String], input: Option<Arc<Vec<u8>>>, budget_ms: u64,
) -> Result<Output, String> {
    run_with_files(volume, args, input, budget_ms, None)
}

/// Run with the foreground desktop's borrowed home and trusted working
/// directory. Neither HOME nor PWD grants access to a different mount.
pub fn run_with_files(
    volume: Arc<Vec<u8>>, args: &[String], input: Option<Arc<Vec<u8>>>, budget_ms: u64,
    desktop: Option<(orbita_fs::DesktopFiles<'_>, &str)>,
) -> Result<Output, String> {
    let command = Foreground::new(volume, budget_ms)?;
    run_checked(command, args, input, desktop)
}

/// A single foreground admission. Its time budget and address mode apply
/// only to the immutable image checked here, including all its members.
pub struct Foreground {
    opened: Instant,
    budget_ms: u64,
    image: crate::image::command::plan::Command,
}

impl Foreground {
    /// Start the deadline before decoding the directory or any mapping plans.
    pub fn new(volume: Arc<Vec<u8>>, budget_ms: u64) -> Result<Self, &'static str> {
        if budget_ms == 0 || budget_ms > MAX_FOREGROUND_MS {
            return Err("invalid foreground time limit");
        }
        let opened = Instant::now();
        let image = crate::image::command::plan::Command::new(volume)?;
        Ok(Self { opened, budget_ms, image })
    }

    /// Only the main program may request the low address window.
    pub fn needs_fixed(&self) -> bool {
        self.image.fixed()
    }
}

/// Consume the admission after the kernel has selected the private root.
/// Include both validation and root setup in preparation time.
pub fn run_checked(
    command: Foreground, args: &[String], input: Option<Arc<Vec<u8>>>,
    desktop: Option<(orbita_fs::DesktopFiles<'_>, &str)>,
) -> Result<Output, String> {
    let Foreground { opened, budget_ms, image } = command;
    let (fs, path) = Store::mount_command(&image);
    drop(image);
    execute(fs, argv(path, args)?, input, desktop, opened, budget_ms, |machine, args, env| {
        machine.load(args, env)
    })
}

// Both admissions have identical capture, cwd and borrowed desktop authority,
// deadlines, execution and cleanup. Only the initial mapping is different.
fn execute(
    mut fs: Store,
    args: Vec<String>,
    input: Option<Arc<Vec<u8>>>,
    desktop: Option<(orbita_fs::DesktopFiles<'_>, &str)>,
    opened: Instant,
    budget_ms: u64,
    load: impl FnOnce(&mut Machine<'_>, &[String], &[String])
        -> Result<super::Registers, String>,
) -> Result<Output, String> {
    let mut env = environment(&mut fs);
    env.push("LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu".into());
    let mut machine = Machine::new(&mut fs, false);
    if let Some((files, cwd)) = desktop {
        machine.bind_files(files, cwd, &mut env);
    }
    capture(&mut machine, input);
    let mut regs = load(&mut machine, &args, &env)?;
    let ready = Instant::now();
    let until = deadline(opened, ready, budget_ms)?;
    machine.expires = Some(until);
    let status = loop {
        if Instant::now() >= until {
            return Err(super::EXECUTION_TIMEOUT.into());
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
        local: counts.local,
        enosys: counts.unsupported,
        missing: counts.missing,
        timers: counts.timers,
        prepare_ms: ready.saturating_duration_since(opened).as_millis() as u64,
        prepare_us: ready.saturating_duration_since(opened).as_micros() as u64,
        #[cfg(all(feature = "command-pages", not(any(feature = "tools", target_os = "orbita"))))]
        command_pages: machine.fs.command_pages.as_ref().map(|m| m.get()),
        run_ms: ready.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreground_decodes_once_and_maps_only_the_checked_version() {
        use crate::image::command::{passes::{Counts, take}, tests::helper_fixture};
        let mut volume = Arc::new(helper_fixture());
        take();
        let command = Foreground::new(volume.clone(), 100).unwrap();
        assert!(!command.needs_fixed());
        assert_eq!(take(), Counts { directory: 1, v3: 3, v4: 2, borrowed: 0 });
        Arc::make_mut(&mut volume).fill(0);
        let (mut fs, path) = Store::mount_command(&command.image);
        drop(command);
        let mut machine = Machine::new(&mut fs, false);
        let regs = machine.load(&[path], &[]).unwrap();
        assert_eq!(machine.vm.read(regs.rip, 1).unwrap(), [0xcc]);
        assert!(machine.vm.write(regs.rip, &[0]).is_err());
        assert_eq!(take(), Counts { borrowed: 2, ..Counts::default() });
    }
    use crate::context::MAP_BASE;

    #[test]
    fn large_initial_mappings_cannot_consume_or_renew_the_process_budget() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(deadline(start, start, 15_000), Ok(at(15_000)));
        assert_eq!(deadline(start, at(19_000), 15_000), Ok(at(34_000)));
        assert_eq!(deadline(start, at(55_000), 15_000), Ok(at(60_000)));
        assert!(deadline(start, at(60_000), 15_000).is_err());
    }

    #[test]
    fn only_a_window_collects_a_bounded_printable_tail_without_backpressure() {
        let mut c = Capture { window: true, ..Capture::default() };
        c.write(Channel::Output, b"private output\n").unwrap();
        assert!(c.diagnostic().is_empty());
        let long = vec![b'x'; OUTPUT + 1];
        assert_eq!(c.write(Channel::Error, &long), Ok(long.len() as u64));
        assert_eq!(c.err.len(), WINDOW_TAIL);
        assert!(c.out.is_empty());
        c.write(Channel::Error, b"\nline\x1b\x00\t\r\n").unwrap();
        c.write(Channel::Error, "message\u{202e}!\n".as_bytes()).unwrap();
        let lines = c.diagnostic();
        assert_eq!(lines[0].len(), 248);
        assert_eq!(lines[1], "stderr  line");
        assert_eq!(lines[2], "stderr  message!");
        c.write(Channel::Error, b"1\n2\n3\n4\n5\n6\n7\n8\n9\n").unwrap();
        assert_eq!(c.diagnostic().len(), 8);
        assert_eq!(c.diagnostic()[0], "stderr  2");
        assert_eq!(c.err.len(), WINDOW_TAIL);
        let mut regular = Capture::default();
        regular.write(Channel::Error, b"cli").unwrap();
        assert!(regular.diagnostic().is_empty());
    }

    #[test]
    fn window_diagnostic_follows_a_duplicate_of_the_original_stderr() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        Capture::watch_window(&mut m);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"missing font").unwrap();
        let fd = m.files(32, [2, 0, 0, 0, 0, 0]).unwrap();
        m.files(3, [2, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(1, [fd, p, 12, 0, 0, 0]), Ok(12));
        assert_eq!(m.capture.unwrap().diagnostic(), ["stderr  missing font"]);
    }

    #[test]
    fn redirected_input_has_pollable_shared_position_no_seek_and_no_host_handle() {
        use super::super::events::{HUP, IN};
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        capture(&mut m, Some(Arc::new(vec![0, 0xff, b'c'])));
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(m.fds[&0].poll_file() & (IN | HUP), IN | HUP);
        let fd = m.files(32, [0; 6]).unwrap();
        assert_eq!(m.files(0, [0, p, 1, 0, 0, 0]), Ok(1));
        assert_eq!(m.files(0, [fd, 0, 2, 0, 0, 0]), Err(14));
        assert_eq!(m.files(8, [fd, 0, 0, 0, 0, 0]), Err(29));
        assert_eq!(m.files(17, [fd, p, 1, 0, 0, 0]), Err(29));
        assert_eq!(m.files(3, [0; 6]), Ok(0));
        assert_eq!(m.files(0, [fd, p + 1, 128, 0, 0, 0]), Ok(2));
        assert_eq!(m.vm.read(p, 3).unwrap(), [0, 0xff, b'c']);
        assert_eq!(m.fds[&(fd as i32)].poll_file(), HUP);
        assert_eq!(m.files(0, [fd, 0, 128, 0, 0, 0]), Ok(0));
    }

    #[test]
    fn streams_are_binary_independent_and_survive_dup2_and_close() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        capture(&mut m, None);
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
