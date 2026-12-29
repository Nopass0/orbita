//! Extra measurements are scoped to one already mapped program. The
//! protected file's cumulative counters survive close/reopen. Subtract the
//! sample taken after mapping so this launch never inherits earlier I/O.
mod payload;
use payload::{Payload, Sample};
use super::{Timing, Window, micros};
use crate::abi::background::linux_window::ParkedDesktop;
use crate::boot::packages::desktop::program_counts;
#[cfg(feature = "desktop-csw-profile")]
use crate::live::session::readonly::csw;
use core::fmt;
use orbita_fs::fat::frozen::ReadCounts;
use orbita_linux_abi::runtime::LaunchProfile;

pub(super) struct Work {
    baseline: ReadCounts,
    #[cfg(feature = "desktop-csw-profile")]
    stages: csw::Sample,
    measured: Option<Summary>,
    #[cfg(feature = "desktop-local-profile")]
    local: Option<crate::abi::foreign::desktop::local_profile::Totals>,
}

struct Summary {
    durations: [u64; 6],
    samples: [u64; 7],
    forks: u64,
    top: [(u16, u64); 8],
    io: Payload,
    #[cfg(feature = "desktop-r128-profile")]
    pairs: u64,
    #[cfg(feature = "desktop-csw-profile")]
    stages: Option<csw::Sample>,
    #[cfg(feature = "desktop-group-profile")]
    groups: Option<orbita_linux_abi::runtime::GroupReport>,
    #[cfg(feature = "desktop-usb-touch")]
    touch: Option<orbita_linux_abi::runtime::Touch>,
    #[cfg(feature = "desktop-usb-touch")]
    probe_us: u64,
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
            #[cfg(feature = "desktop-r128-profile")]
            pairs: b.pairs.checked_sub(a.pairs)?,
            #[cfg(feature = "desktop-csw-profile")]
            stages: None,
            #[cfg(feature = "desktop-group-profile")]
            groups: p.groups,
            #[cfg(feature = "desktop-usb-touch")]
            touch: p.touch,
            #[cfg(feature = "desktop-usb-touch")]
            probe_us: 0,
        })
    }
}

impl Window {
    pub(in crate::abi::background::linux_window) fn start_work(&mut self, app: &mut ParkedDesktop) {
        if let Self::Source { name, profile: Some(t), .. } = self
            && let Some(baseline) = program_counts(name)
        {
            t.work = Some(Work {
                baseline, measured: None,
                #[cfg(feature = "desktop-csw-profile")]
                stages: csw::sample(),
                #[cfg(feature = "desktop-local-profile")]
                local: Some(Default::default()),
            });
            app.profile_launch(micros);
        }
    }

    pub(in crate::abi::background::linux_window) fn stop_work(&mut self, app: &mut ParkedDesktop) {
        if let Self::Source { name, profile: Some(t), .. } = self
            && let Some(w) = t.work.as_mut()
        {
            #[cfg(feature = "desktop-usb-touch")]
            let probe_us = {
                use crate::abi::{CloneFrames, foreign::desktop::library_root};
                let started = micros();
                let expected = library_root();
                let frames = CloneFrames::new();
                app.inspect_primary(|at, count, rights| {
                    let root = expected.filter(|&r| Some(r) == library_root())?;
                    let bits = orbita_mm::paging::sparse::observed(&frames, root, at, count, rights)?;
                    (Some(root) == library_root()).then_some(bits)
                });
                micros().saturating_sub(started)
            };
            if let Some(p) = app.finish_launch_profile()
                && let Some(end) = program_counts(name)
            {
                w.measured = Summary::measure(w.baseline, end, p);
                #[cfg(feature = "desktop-csw-profile")]
                if let Some(row) = &mut w.measured {
                    row.stages = csw::sample().since(
                        w.stages, row.io.commands, row.io.sectors, row.io.wait_ns,
                    );
                }
                #[cfg(feature = "desktop-usb-touch")]
                if let Some(row) = &mut w.measured { row.probe_us = probe_us; }
            }
        }
    }
}

#[cfg(feature = "desktop-local-profile")]
impl super::Source {
    pub(in crate::abi::background::linux_window) fn profile_local(
        &mut self,
        part: Option<crate::abi::foreign::desktop::local_profile::Totals>,
    ) {
        if let Some(w) = self.timeline().and_then(|t| t.work.as_mut()) {
            w.local = w.local.take().zip(part).and_then(|(old, new)| old.plus(new));
        }
    }
}

impl Timing {
    pub(super) fn emit_work(&self, owner: u32) {
        if let Some(row) = self.work.as_ref().and_then(|w| w.measured.as_ref()) {
            orbita_platform::log_record_fmt(format_args!("usb-work: pid={owner} {row}"));
            #[cfg(feature = "desktop-group-profile")]
            if let Some(groups) = &row.groups {
                orbita_platform::log_record_fmt(format_args!("usb-groups: pid={owner} {groups}"));
                #[cfg(feature = "desktop-r128-profile")]
                orbita_platform::log_record_fmt(format_args!(
                    "usb-r128: pid={owner} mode={} pairs={} groups={}",
                    u8::from(cfg!(feature = "desktop-r128")), row.pairs, groups.wide_reads(),
                ));
            }
            #[cfg(feature = "desktop-csw-profile")]
            if let Some(stages) = &row.stages {
                orbita_platform::log_record_fmt(format_args!("usb-csw: pid={owner} {stages}"));
            }
            #[cfg(feature = "desktop-local-profile")]
            if let Some(replies) = self.work.as_ref().and_then(|w| w.local.as_ref()) {
                orbita_platform::log_record_fmt(format_args!("usb-local: pid={owner} {replies}"));
            }
            #[cfg(feature = "desktop-usb-touch")]
            if let Some(t) = &row.touch {
                orbita_platform::log_record_fmt(format_args!(
                    "usb-touch: pid={owner} probe_us={}{t}", row.probe_us,
                ));
            }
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
