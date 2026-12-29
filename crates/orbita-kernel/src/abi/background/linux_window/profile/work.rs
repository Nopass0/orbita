//! Extra measurements are scoped to one already mapped program. The
//! protected file's cumulative counters survive close/reopen. Subtract the
//! sample taken after mapping so this launch never inherits earlier I/O.
mod payload;
use payload::{Payload, Sample};
use super::{Timing, Window, micros};
use crate::abi::background::linux_window::ParkedDesktop;
use crate::boot::packages::desktop::program_counts;
use core::fmt;
use orbita_fs::fat::frozen::ReadCounts;
use orbita_linux_abi::runtime::LaunchProfile;

pub(super) struct Work {
    baseline: ReadCounts,
    measured: Option<Summary>,
}

struct Summary {
    durations: [u64; 6],
    samples: [u64; 7],
    forks: u64,
    top: [(u16, u64); 8],
    io: Payload,
}

impl From<ReadCounts> for Sample {
    fn from(c: ReadCounts) -> Self {
        Self {
            metadata: [c.metadata_commands, c.metadata_sectors, c.extents],
            good: c.clock_ok && c.errors == 0,
            payload: Payload {
                commands: c.commands,
                sectors: c.sectors,
                reads: c.reads,
                bytes: c.bytes,
                wait_ns: c.wait_ns,
            },
        }
    }
}

impl Summary {
    fn measure(a: ReadCounts, b: ReadCounts, p: LaunchProfile) -> Option<Self> {
        Some(Self {
            durations: [p.enter, p.dispatch, p.service, p.rotate_timer, p.rotate_syscall, p.parked],
            samples: [p.client, p.linker, p.libc, p.qt, p.text, p.wayland, p.other],
            forks: p.forks,
            top: p.top,
            io: Sample::from(b).since(Sample::from(a))?,
        })
    }
}

impl Window {
    pub(in crate::abi::background::linux_window) fn start_work(&mut self, app: &mut ParkedDesktop) {
        if let Self::Source { name, profile: Some(t), .. } = self
            && let Some(baseline) = program_counts(name)
        {
            t.work = Some(Work { baseline, measured: None });
            app.profile_launch(micros);
        }
    }

    pub(in crate::abi::background::linux_window) fn stop_work(&mut self, app: &mut ParkedDesktop) {
        if let Self::Source { name, profile: Some(t), .. } = self
            && let Some(w) = t.work.as_mut()
            && let Some(p) = app.finish_launch_profile()
            && let Some(end) = program_counts(name)
        {
            w.measured = Summary::measure(w.baseline, end, p);
        }
    }
}

impl Timing {
    pub(super) fn emit_work(&self, owner: u32) {
        if let Some(row) = self.work.as_ref().and_then(|w| w.measured.as_ref()) {
            orbita_platform::log_record_fmt(format_args!("usb-work: pid={owner} {row}"));
        }
    }
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [enter, dispatch, service, timer, rotate, park] = self.durations;
        write!(f, "enter_us={enter} dispatch_us={dispatch} service_us={service} timer_us={timer} rotate_us={rotate} parked_us={park}")?;
        write!(f, " commands={} sectors={} reads={} bytes={} wait_ns={} forks={}",
               self.io.commands, self.io.sectors, self.io.reads, self.io.bytes, self.io.wait_ns, self.forks)?;
        let [client, linker, libc, qt, text, wayland, other] = self.samples;
        write!(f, " samples={client},{linker},{libc},{qt},{text},{wayland},{other} top=")?;
        for (i, (number, time)) in self.top.iter().enumerate() {
            if i != 0 { f.write_str(",")?; }
            write!(f, "{number}/{time}")?;
        }
        Ok(())
    }
}
