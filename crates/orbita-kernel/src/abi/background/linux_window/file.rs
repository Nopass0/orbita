//! Keep a large package transfer off the synchronous shell launch path.
//! The owner is the original desktop job. No staging file or second task.
use super::{Desktop, DesktopGrant, MemoryVolume, ParkedDesktop, String, WindowFailure, WindowProgram};
use orbita_shell::{WindowRead, WindowSource};

pub(super) enum Window {
    Loading {
        read: WindowRead,
        #[cfg(feature = "test-kit")]
        cost: Cost,
    },
    Checked(WindowProgram),
    #[cfg(feature = "test-source-window")]
    Source {
        name: String,
        pending: Option<alloc::boxed::Box<super::source::Pending>>,
    },
}

#[cfg(feature = "test-kit")]
#[derive(Default)]
pub(super) struct Cost {
    slices: u64,
    total_us: u64,
    max_us: u64,
    full_bytes: usize,
    over_16ms: u64,
}

impl Window {
    pub(super) fn select(file: WindowSource<'_>) -> Result<Self, &'static str> {
        if let Some(read) = file.begin()? {
            return Ok(Self::Loading {
                read,
                #[cfg(feature = "test-kit")]
                cost: Cost::default(),
            });
        }
        WindowProgram::new(file.load()?).map(Self::Checked)
    }

    pub(super) fn ready(&self) -> Result<&WindowProgram, &'static str> {
        match self {
            Self::Checked(program) => Ok(program),
            Self::Loading { .. } => Err("incomplete window file"),
            #[cfg(feature = "test-source-window")]
            Self::Source { .. } => Err("a source window has no v5 package"),
        }
    }

    pub(super) fn name(&self) -> Result<&str, &'static str> {
        #[cfg(feature = "test-source-window")]
        if let Self::Source { name, .. } = self {
            return Ok(name);
        }
        Ok(self.ready()?.name())
    }

    pub(super) fn open_private(
        &mut self, args: &[String], _volume: &mut MemoryVolume,
    ) -> Result<Desktop<'static>, String> {
        #[cfg(feature = "test-source-window")]
        if let Self::Source { pending, .. } = self {
            let launch = pending.take().ok_or("source window already started")?;
            return Desktop::open_source(launch.admit(_volume)?, args);
        }
        Desktop::open_command(self.ready()?, args)
    }

    pub(super) fn open_in(
        &mut self, args: &[String], grant: DesktopGrant, volume: &mut MemoryVolume,
    ) -> Result<ParkedDesktop, WindowFailure> {
        #[cfg(feature = "test-source-window")]
        if let Self::Source { pending, .. } = self {
            let launch = pending.take().ok_or(WindowFailure::Revoked)?;
            let program = launch.admit(volume).map_err(|_| WindowFailure::Revoked)?;
            return ParkedDesktop::open_source_in(program, args, grant, volume);
        }
        let program = self.ready().map_err(|error| WindowFailure::Client(error.into()))?;
        ParkedDesktop::open_in(program, args, grant, volume)
    }

    pub(super) fn advance(&mut self) -> Result<bool, &'static str> {
        let Self::Loading {
            read,
            #[cfg(feature = "test-kit")]
            cost,
        } = self else {
            return Ok(true);
        };
        let turn = read.turn(|| (crate::gui::now_s() * 1_000_000.) as u64)?;
        #[cfg(feature = "test-kit")]
        {
            let elapsed = turn.elapsed_us;
            cost.slices += 1;
            cost.total_us = cost.total_us.saturating_add(elapsed);
            cost.over_16ms += u64::from(elapsed > 16_000);
            cost.max_us = cost.max_us.max(elapsed);
        }
        let Some(version) = turn.complete else {
            #[cfg(feature = "test-kit")]
            {
                // The FAT reader fills the entire aligned budget on every
                // incomplete step, including across fragmented clusters.
                cost.full_bytes += turn.budget;
            }
            return Ok(false);
        };
        #[cfg(feature = "test-kit")]
        let size = version.len();
        let program = WindowProgram::new(version)?;
        #[cfg(feature = "test-kit")]
        orbita_platform::log_line_fmt(format_args!(
            "linux: Wayland file bytes={size} max_bytes={} slices={} read_us={} max_us={} full_bytes={} last_limit={} over_16ms={}",
            WindowRead::MAX_TURN_BYTES, cost.slices, cost.total_us, cost.max_us,
            cost.full_bytes, turn.budget, cost.over_16ms,
        ));
        *self = Self::Checked(program);
        Ok(true)
    }
}
