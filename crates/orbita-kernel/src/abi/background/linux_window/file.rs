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
    #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
    Source {
        #[cfg(feature = "desktop-usb-profile")]
        profile: Option<alloc::boxed::Box<super::profile::Timing>>,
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
    pub(super) fn diagnostics(&self) -> bool {
        #[cfg(all(feature = "desktop-source-window", not(feature = "test-source-window")))]
        if matches!(self, Self::Source { .. }) {
            return false;
        }
        true
    }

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
            #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
            Self::Source { .. } => Err("a source window has no v5 package"),
        }
    }

    pub(super) fn name(&self) -> Result<&str, &'static str> {
        #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
        if let Self::Source { name, .. } = self {
            return Ok(name);
        }
        Ok(self.ready()?.name())
    }

    pub(super) fn open_private(
        &mut self, args: &[String], _volume: &mut MemoryVolume,
    ) -> Result<Desktop<'static>, String> {
        #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
        if let Self::Source { pending, .. } = self {
            #[cfg(feature = "desktop-usb-profile")]
            let checking = crate::abi::foreign::source::micros();
            let launch = pending.take().ok_or("source window already started")?;
            let program = launch.admit(_volume)?;
            #[cfg(feature = "desktop-usb-profile")]
            self.profile_checked(checking);
            #[cfg(feature = "desktop-tcp-reopen")]
            return super::recent::open(program, args, _volume.desktop_epoch());
            #[cfg(not(feature = "desktop-tcp-reopen"))]
            return Desktop::open_source(program, args);
        }
        Desktop::open_command(self.ready()?, args)
    }

    pub(super) fn open_in(
        &mut self, args: &[String], grant: DesktopGrant, volume: &mut MemoryVolume,
    ) -> Result<ParkedDesktop, WindowFailure> {
        #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
        if let Self::Source { pending, .. } = self {
            #[cfg(feature = "desktop-usb-profile")]
            let checking = crate::abi::foreign::source::micros();
            let launch = pending.take().ok_or(WindowFailure::Revoked)?;
            let program = launch.admit(volume).map_err(|_| WindowFailure::Revoked)?;
            #[cfg(feature = "desktop-usb-profile")]
            self.profile_checked(checking);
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
