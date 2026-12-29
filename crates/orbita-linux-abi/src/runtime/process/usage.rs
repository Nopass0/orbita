//! Native accounting for x86-64 getrusage, wait and the two CPU clocks.
//! A charge describes completed CPU work. It never spans a task switch,
//! a scheduler retry, an event wait, a stopped window or a peer join.
use super::{Family, Machine, Result};
use crate::{kernel::CpuTime, runtime::signals::Local, time::Instant};

#[derive(Clone, Copy, Default)]
pub(in crate::runtime) struct Counts {
    cpu: CpuTime,
    peak_kib: u64,
    minor: u64,
    major: u64,
    blocks: u64,
    voluntary: u64,
    involuntary: u64,
}

impl Counts {
    pub(super) fn include(&mut self, part: Self) {
        self.cpu.add(part.cpu);
        self.peak_kib = self.peak_kib.max(part.peak_kib);
        self.minor = self.minor.saturating_add(part.minor);
        self.major = self.major.saturating_add(part.major);
        self.blocks = self.blocks.saturating_add(part.blocks);
        self.voluntary = self.voluntary.saturating_add(part.voluntary);
        self.involuntary = self.involuntary.saturating_add(part.involuntary);
    }

    pub(super) fn encoded(self) -> [u8; 144] {
        // Two 64-bit timevals followed by fourteen signed longs. Linux
        // leaves the integral memory sizes, swap, message and signal
        // fields unused. The native file overlay has no block writes.
        let mut fields = [0u64; 18];
        for (at, ns) in [(0, self.cpu.user_ns), (2, self.cpu.system_ns)] {
            fields[at] = ns / 1_000_000_000;
            fields[at + 1] = ns / 1_000 % 1_000_000;
        }
        fields[4] = self.peak_kib;
        fields[8] = self.minor;
        fields[9] = self.major;
        fields[11] = self.blocks;
        fields[16] = self.voluntary;
        fields[17] = self.involuntary;
        let mut bytes = [0; 144];
        for (dst, value) in bytes.as_chunks_mut::<8>().0.iter_mut().zip(fields) {
            *dst = value.min(i64::MAX as u64).to_le_bytes();
        }
        bytes
    }
}

#[derive(Default)]
pub(super) struct Group {
    own: Counts,
    pub(super) children: Counts,
}

impl Group {
    pub(super) fn remember_image(&mut self, peak: u64) {
        self.own.peak_kib = self.own.peak_kib.max(peak);
    }

    pub(super) fn at_exit(&self, peak: u64) -> Counts {
        let mut total = self.own;
        total.peak_kib = total.peak_kib.max(peak);
        total.include(self.children);
        total
    }
}

impl Family {
    fn charge(&mut self, local: &mut Local, part: Counts) {
        // Charge immediately so the process retains CPU from exited threads.
        self.active.usage.own.include(part);
        local.usage.include(part);
    }

    pub(in crate::runtime) fn charge_cpu(&mut self, local: &mut Local, cpu: CpuTime) {
        self.charge(
            local,
            Counts {
                cpu,
                ..Counts::default()
            },
        );
    }
}

pub(in crate::runtime) struct SystemStart {
    at: Instant,
    io: Option<(u64, u64)>,
}

impl SystemStart {
    fn completed(self, elapsed_ns: u64, after: Option<(u64, u64)>, fault: bool) -> Counts {
        // Never attribute an interval of unknown device activity to the CPU.
        let Some(((start, blocks), (end, done))) = self.io.zip(after) else {
            return Counts::default();
        };
        let blocks = done.saturating_sub(blocks);
        let system_ns = elapsed_ns.saturating_sub(end.saturating_sub(start));
        Counts {
            cpu: CpuTime {
                user_ns: 0,
                system_ns,
            },
            minor: u64::from(fault && blocks == 0),
            major: u64::from(fault && blocks != 0),
            blocks,
            ..Counts::default()
        }
    }
}

impl Machine<'_> {
    fn disk_usage(&self) -> Option<(u64, u64)> {
        #[cfg(all(feature = "source-desktop-index", not(any(feature = "tools", target_os = "orbita"))))]
        if let Some(system) = &self.fs.pending.system {
            let (wait, blocks) = system.io_usage()?;
            let (main_wait, main_blocks) = self.fs.pending.owner.as_ref()
                .map_or(Some((0, 0)), |source| source.io_usage())?;
            return Some((wait.saturating_add(main_wait), blocks.saturating_add(main_blocks)));
        }
        #[cfg(feature = "demand-libraries")]
        if let Some(owner) = &self.fs.pending.owner {
            return owner.io_usage();
        }
        Some((0, 0))
    }

    pub(in crate::runtime) fn start_system(&self) -> SystemStart {
        SystemStart {
            io: self.disk_usage(),
            at: Instant::now(),
        }
    }

    pub(in crate::runtime) fn finish_system(&mut self, start: SystemStart, fault: bool) {
        let elapsed = start.at.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        let part = start.completed(elapsed, self.disk_usage(), fault);
        self.family.charge(&mut self.local, part);
    }

    pub(in crate::runtime) fn account_switch(&mut self, blocked: bool) {
        self.family.charge(
            &mut self.local,
            Counts {
                voluntary: u64::from(blocked),
                involuntary: u64::from(!blocked),
                ..Counts::default()
            },
        );
    }

    fn usage_for(&self, who: i32) -> Result<Counts> {
        let group = &self.family.active.usage;
        let mut report = match who {
            -1 => return Ok(group.children),
            0 => group.own,
            1 => self.local.usage,
            _ => return Err(22),
        };
        // Linux reports the process address-space high-water mark for a
        // thread too. Keep the peak across successful image replacement.
        report.peak_kib = group.own.peak_kib.max(self.vm.peak_resident_kib());
        Ok(report)
    }

    pub(in crate::runtime) fn getrusage(&mut self, who: u64, out: u64) -> Result<u64> {
        let report = self.usage_for(who as i32)?;
        self.vm.write(out, &report.encoded())?;
        Ok(0)
    }

    pub(in crate::runtime) fn cpu_duration(&self, thread: bool) -> core::time::Duration {
        let cpu = if thread {
            self.local.usage.cpu
        } else {
            self.family.active.usage.own.cpu
        };
        core::time::Duration::from_nanos(cpu.user_ns.saturating_add(cpu.system_ns))
    }
}

#[cfg(test)]
mod tests;
