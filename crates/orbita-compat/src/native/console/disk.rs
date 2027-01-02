//! Restricted immutable disk input. Actual I/O is exclusively a stopped
//! owner's operation. The ordinary synchronous dispatch path cannot use it.
use super::{Action, Arc, Console, Host, Platform, Vec};
use crate::{Error, Result, native::image::source::{DiskImage, Gate}};
use orbita_fs::FileSource;
#[cfg(feature = "source-desktop-extra")]
use crate::native::image::source::DesktopSupplement;

pub(super) struct Input {
    source: Arc<dyn FileSource>,
    size: usize,
    used: usize,
}

impl Console {
    /// Bind one range-capable source exclusively to a pinned desktop reader.
    pub fn bind_desktop_disk(&mut self, source: Arc<dyn FileSource>) -> Result<()> {
        if self.platform != Platform::Linux || self.input.is_some() || self.services.is_some()
            || self.reader.is_some() || self.disk.is_some()
        {
            return Err(Error::Service);
        }
        let size = source.range_len().ok_or(Error::Service)?;
        self.reader = Some(Gate::desktop(size)?);
        self.disk = Some(Input { source, size, used: 0 });
        Ok(())
    }

    /// A read from this process must unwind to its original kernel stack.
    pub fn desktop_disk_request(&self, nr: u64) -> bool {
        self.disk.is_some() && matches!(nr, 0 | 17)
    }

    /// Complete a single bounded source read after leaving the syscall
    /// stack and releasing the process lock. No operation follows a failure.
    pub fn desktop_disk_read(&mut self, host: &mut impl Host, nr: u64, args: [u64; 6]) -> Action {
        let (Some(input), Some(reader)) = (&mut self.disk, &mut self.reader) else {
            return Action::Exit(126);
        };
        let ok = reader.disk_read(&mut input.used, input.size, nr, args, |range| {
            // The exact pinned reader can request up to 64 program records.
            // Recheck before allocating even for kernel-originated callers.
            if range.is_empty() || range.len() > 3584 || input.source.range_len() != Some(input.size) {
                return false;
            }
            let mut buf = Vec::new();
            if buf.try_reserve_exact(range.len()).is_err() {
                return false;
            }
            buf.resize(range.len(), 0);
            input.source.read_at(range.start, &mut buf) == Ok(buf.len())
                && host.write(args[1], &buf)
        });
        if ok { Action::Resume(args[2]) } else { Action::Exit(126) }
    }

    /// Retire the reader and return a layout tied to this exact version.
    /// The caller must reauthorize it before constructing the application.
    pub fn desktop_disk_launch(self, status: i32) -> Result<(DiskImage, usize)> {
        self.disk_plan(status, #[cfg(feature = "source-desktop-extra")] || None)
    }

    /// Bind the independently pinned supplement only on a checked request
    /// for one of its catalog IDs. Reauthorize both handles at dispatch.
    #[cfg(feature = "source-desktop-extra")]
    pub fn desktop_disk_with_supplement(
        self, status: i32, open: impl FnOnce() -> Option<DesktopSupplement>,
    ) -> Result<(DiskImage, usize)> {
        self.disk_plan(status, open)
    }

    fn disk_reply(self, status: i32) -> Result<(Gate, Input, Vec<u8>)> {
        if status != 0 || !self.errors.is_empty() || self.services.is_some() || self.input.is_some() {
            return Err(Error::Format);
        }
        let gate = self.reader.ok_or(Error::Format)?;
        let input = self.disk.ok_or(Error::Format)?;
        Ok((gate, input, self.output))
    }

    /// Complete only the separately sealed child profile. The caller
    /// checks the immutable parent, child and available system modules.
    #[cfg(feature = "source-desktop-tool")]
    pub fn desktop_tool_launch(self, status: i32) -> Result<(DiskImage, usize)> {
        let (gate, input, reply) = self.disk_reply(status)?;
        let plan = gate.finish_tool(input.source, input.size, input.used, &reply)?;
        Ok((plan, input.used))
    }

    /// Restrict a normal four-span helper to one browser's existing system.
    #[cfg(feature = "source-desktop-crashpad")]
    pub fn desktop_crashpad_launch(
        self, status: i32, extra: &DesktopSupplement,
    ) -> Result<crate::native::image::source::crashpad::Handler> {
        let (gate, input, reply) = self.disk_reply(status)?;
        gate.finish_crashpad(input.source, input.size, input.used, &reply, extra)
    }

    /// Admit only the page-verified reporter attached to this exact owner.
    #[cfg(feature = "source-desktop-origin-reporter")]
    pub fn desktop_origin_reporter_launch(
        self, status: i32, files: &crate::native::image::source::origin::Pair,
        extra: &DesktopSupplement,
    ) -> Result<crate::native::image::source::origin::reporter::Reporter> {
        let (gate, input, reply) = self.disk_reply(status)?;
        gate.finish_origin_reporter(input.source, input.size, input.used, &reply, files, extra)
    }

    /// Accept the private origin profile only for its immutable registered pair.
    /// The result cannot be used as an ordinary desktop or executable helper.
    #[cfg(feature = "source-desktop-origin")]
    pub fn desktop_origin_launch(
        self, status: i32, files: &crate::native::image::source::origin::Pair,
        extra: DesktopSupplement,
    ) -> Result<(crate::native::image::source::origin::Program, usize)> {
        let (gate, input, reply) = self.disk_reply(status)?;
        let program = gate.finish_origin(input.source, input.size, input.used, &reply, files, extra)?;
        Ok((program, input.used))
    }

    fn disk_plan(
        self, status: i32,
        #[cfg(feature = "source-desktop-extra")] open: impl FnOnce() -> Option<DesktopSupplement>,
    ) -> Result<(DiskImage, usize)> {
        let (gate, input, reply) = self.disk_reply(status)?;
        let plan = gate.finish_disk(
            input.source, input.size, input.used, &reply,
            #[cfg(feature = "source-desktop-extra")]
            open,
        )?;
        Ok((plan, input.used))
    }
}
