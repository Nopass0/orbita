//! A private source admission retains no disk handle or live login borrow.
//! The authenticated reader has already exited when the job is queued.
use super::{Arc, Box, Desktop, MemoryVolume, String, Vec, file::Window, queue_window};
use crate::abi::foreign::source::{launch, micros};
use orbita_compat::native::image::source::{Launch, authorize};
use orbita_fs::diskfs::OrbitaDiskFs;
use orbita_linux_abi::runtime::console::linked::SourceWindow;
use orbita_platform::log_record_fmt;

/// The job scheduler also checks the login epoch on every turn.
pub(super) struct Pending {
    uid: u32,
    path: String,
    program: SourceWindow,
}

impl Pending {
    pub(super) fn open(
        self: Box<Self>, fs: &mut MemoryVolume, args: &[String],
    ) -> Result<Desktop<'static>, String> {
        // Between queueing and the first root switch the owner may have
        // revoked execute permission, renamed or replaced the original.
        authorize(fs, self.uid, &self.path, &self.program.version())
            .map_err(|_| "source window permission revoked")?;
        Desktop::open_source(self.program, args)
    }
}

pub(crate) fn start_source(
    path: &str,
    version: Arc<Vec<u8>>,
    args: &[String],
    uid: u32,
    fs: &mut MemoryVolume,
    (system, disk): (&OrbitaDiskFs, &mut crate::disk::SystemDisk),
) -> Result<u32, String> {
    // The clock and reader markers use the same clock as the first actual
    // snapshot. Charges for module verification and queueing stay separate.
    let mut counters = (0, 0, 0);
    #[cfg(feature = "test-source-disk")]
    let mut counts = None;
    let pid = launch(fs, uid, path, version, |fs, entry, _records| {
        let Launch::Linked(main) = entry else {
            return Err("bg: expected a linked Wayland client".into());
        };
        let opened = micros();
        #[cfg(feature = "test-source-disk")]
        let disk = &mut crate::disk::LinkedReader(disk);
        let program = SourceWindow::open(main, path, system, disk).map_err(|reason| {
            log_record_fmt(format_args!(
                "source-window: rejected stage=admission opened_us={opened} refused_us={}", micros(),
            ));
            reason
        })?;
        counters = (opened, micros(), program.system_bytes());
        #[cfg(feature = "test-source-disk")]
        {
            counts = Some(program.disk_counts());
        }
        let window = Window::Source {
            name: program.name().into(),
            pending: Some(Box::new(Pending { uid, path: path.into(), program })),
        };
        queue_window(window, args, uid, fs, None)
    })?;
    let (opened, verified, bytes) = counters;
    log_record_fmt(format_args!(
        "source-window: pid={pid} system_bytes={bytes} opened_us={opened} verified_us={verified}",
    ));
    #[cfg(feature = "test-source-disk")]
    if let Some(counts) = counts {
        log_record_fmt(format_args!(
            "source-disk: pid={pid} requests={} sectors={} callback_bytes={}",
            counts.requests, counts.sectors, counts.callback_bytes,
        ));
    }
    Ok(pid)
}
