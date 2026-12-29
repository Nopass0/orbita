//! A private admission retains only its immutable input and the checked system.
//! The authenticated reader has already exited when the job is queued.
use super::{Arc, Box, DesktopGrant, MemoryVolume, String, Vec, file::Window, queue_window};
use crate::abi::foreign::source::{Authority, launch};
#[cfg(feature = "test-source-window")]
use crate::abi::foreign::source::micros;
use orbita_compat::native::image::source::Launch;
#[cfg(not(feature = "desktop-source-window"))]
use orbita_fs::diskfs::OrbitaDiskFs;
use orbita_linux_abi::runtime::console::linked::SourceWindow;
#[cfg(feature = "test-source-window")]
use orbita_platform::log_record_fmt;

/// The job scheduler also checks the login epoch on every turn.
pub(super) struct Pending {
    uid: u32,
    path: String,
    program: SourceWindow,
    authority: Option<Authority>,
}

impl Pending {
    pub(super) fn admit(
        self: Box<Self>, fs: &mut MemoryVolume,
    ) -> Result<SourceWindow, String> {
        // Between queueing and the first root switch the owner may have
        // revoked execute permission, renamed or replaced the original.
        #[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
        if let Some(system) = self.program.application_system() {
            crate::abi::foreign::source::desktop::recheck(
                fs, self.uid, &self.path, &self.program, system,
            )?;
            return Ok(self.program);
        }
        self.authority.ok_or("source window authority lost")?
            .check(fs, self.uid, &self.path, self.program.resident_version()?)
            .map_err(|_| "source window permission revoked")?;
        Ok(self.program)
    }
}

#[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
pub(crate) fn start_mounted(
    path: &str, source: Arc<dyn orbita_fs::FileSource>, args: &[String], uid: u32,
    fs: &mut MemoryVolume, grant: Option<DesktopGrant>,
) -> Result<u32, String> {
    #[cfg(feature = "desktop-usb-files")]
    if source.range_len().is_some_and(|len| len < orbita_compat::MAX_FILE) {
        use orbita_compat::native::image::source::CompactFile;
        let boot = crate::boot::packages::desktop::disk_source(fs, path)
            .map_err(|_| "bg: mounted program unavailable")?;
        let file = CompactFile::read(fs, uid, path, source, &boot)
            .map_err(|_| "bg: cannot read selected program")?;
        return start_client(path, file.bytes(), args, uid, fs, grant, Authority::Usb(file));
    }
    let program = crate::abi::foreign::source::desktop::open_file(fs, uid, path, source)?;
    queue_desktop(path, program, args, uid, fs, grant)
}

#[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
fn queue_desktop(
    path: &str, program: SourceWindow, args: &[String], uid: u32, fs: &mut MemoryVolume,
    grant: Option<DesktopGrant>,
) -> Result<u32, String> {
    let window = Window::Source {
        name: program.name().into(),
        pending: Some(Box::new(Pending { uid, path: path.into(), program, authority: None })),
    };
    let pid = queue_window(window, args, uid, fs, grant)?;
    #[cfg(feature = "test-source-window")]
    log_record_fmt(format_args!("desktop-source: queued pid={pid} time_us={}", micros()));
    Ok(pid)
}

pub(crate) fn start_source(
    path: &str,
    version: Arc<Vec<u8>>,
    args: &[String],
    uid: u32,
    fs: &mut MemoryVolume,
    #[cfg(not(feature = "desktop-source-window"))]
    (system, disk): (&OrbitaDiskFs, &mut crate::disk::SystemDisk),
    grant: Option<DesktopGrant>,
) -> Result<u32, String> {
    #[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
    if version.len() > orbita_compat::MAX_FILE
        || orbita_compat::native::image::source::mounted_program(path)
    {
        let program = crate::abi::foreign::source::desktop::open(fs, uid, path, version)?;
        return queue_desktop(path, program, args, uid, fs, grant);
    }
    start_client(
        path, version, args, uid, fs,
        #[cfg(not(feature = "desktop-source-window"))]
        (system, disk),
        grant, Authority::Home,
    )
}

fn start_client(
    path: &str, version: Arc<Vec<u8>>, args: &[String], uid: u32, fs: &mut MemoryVolume,
    #[cfg(not(feature = "desktop-source-window"))]
    (system, disk): (&OrbitaDiskFs, &mut crate::disk::SystemDisk),
    grant: Option<DesktopGrant>, authority: Authority,
) -> Result<u32, String> {
    // The clock and reader markers use the same clock as the first actual
    // snapshot. Charges for module verification and queueing stay separate.
    #[cfg(feature = "test-source-window")]
    let mut counters = (0, 0, 0);
    #[cfg(all(feature = "test-source-disk", not(feature = "desktop-source-window")))]
    let mut counts = None;
    let pid = launch(fs, uid, path, version, authority, |fs, entry, _records, authority| {
        let Launch::Linked(main) = entry else {
            return Err("bg: expected a linked Wayland client".into());
        };
        #[cfg(feature = "test-source-window")]
        let opened = micros();
        #[cfg(all(feature = "test-source-disk", not(feature = "desktop-source-window")))]
        let disk = &mut crate::disk::LinkedReader(disk);
        #[cfg(not(feature = "desktop-source-window"))]
        let program = SourceWindow::open(main, path, system, disk);
        #[cfg(feature = "desktop-source-window")]
        let program = SourceWindow::desktop(main, path, crate::source_system::files()?);
        #[cfg(feature = "test-source-window")]
        let program = program.inspect_err(|_| {
            log_record_fmt(format_args!(
                "source-window: rejected stage=admission opened_us={opened} refused_us={}", micros(),
            ));
        });
        let program = program?;
        #[cfg(feature = "test-source-window")]
        { counters = (opened, micros(), program.system_bytes()); }
        #[cfg(all(feature = "test-source-disk", not(feature = "desktop-source-window")))]
        {
            counts = Some(program.disk_counts());
        }
        let window = Window::Source {
            name: program.name().into(),
            pending: Some(Box::new(Pending {
                uid, path: path.into(), program, authority: Some(authority),
            })),
        };
        queue_window(window, args, uid, fs, grant)
    })?;
    #[cfg(feature = "test-source-window")]
    {
        let (opened, verified, bytes) = counters;
        log_record_fmt(format_args!(
            "source-window: pid={pid} system_bytes={bytes} opened_us={opened} verified_us={verified}",
        ));
        #[cfg(all(feature = "test-source-disk", not(feature = "desktop-source-window")))]
        if let Some(counts) = counts {
            log_record_fmt(format_args!(
                "source-disk: pid={pid} requests={} sectors={} callback_bytes={}",
                counts.requests, counts.sectors, counts.callback_bytes,
            ));
        }
    }
    Ok(pid)
}
