//! A private admission retains only its immutable input and the checked system.
//! The authenticated reader has already exited when the job is queued.
use super::{Arc, Box, DesktopGrant, MemoryVolume, String, Vec, file::Window};
use crate::abi::foreign::source::{Authority, Request, launch};
#[cfg(any(feature = "test-source-window", feature = "desktop-usb-profile"))]
use crate::abi::foreign::source::micros;
#[cfg(feature = "desktop-usb-profile")]
use super::profile::Timing;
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
    #[cfg(feature = "desktop-usb-files")]
    pub(super) fn open_tcp(
        self: Box<Self>, fs: &mut MemoryVolume, check: super::SourceTcp,
        #[cfg(feature = "desktop-usb-profile")] checked: impl FnOnce(),
    ) -> Result<super::Desktop<'static>, String> {
        // This path cannot bind a home, optional USB data or helpers.
        let system = self.program.application_system().ok_or("missing application system")?;
        crate::abi::foreign::source::desktop::recheck(
            fs, self.uid, &self.path, &self.program, system,
        )?;
        #[cfg(feature = "desktop-usb-profile")]
        checked();
        let dial = orbita_linux_abi::kernel::tcp::stack::connect::<super::network::Network>;
        super::Desktop::open_source_with_tcp(self.program, check, dial)
    }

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
            #[cfg(feature = "desktop-usb-resources")]
            if self.program.disk_source().is_some() {
                return self.bind_data(fs);
            }
            return Ok(self.program);
        }
        self.authority.as_ref().ok_or("source window authority lost")?
            .check(fs, self.uid, &self.path, self.program.resident_version()?)
            .map_err(|_| "source window permission revoked")?;
        #[cfg(feature = "desktop-usb-resources")]
        if matches!(self.authority, Some(Authority::Usb(_))) {
            return self.bind_data(fs);
        }
        Ok(self.program)
    }

    #[cfg(feature = "desktop-usb-resources")]
    fn bind_data(self: Box<Self>, fs: &mut MemoryVolume) -> Result<SourceWindow, String> {
        let items = crate::boot::packages::desktop::program_data(fs, &self.path)
            .map_err(|_| "source data registration lost")?;
        let empty = items.is_empty();
        #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
        let empty = empty && !self.program.has_source_tool();
        if empty { return Ok(self.program); }
        let compact = match &self.authority {
            Some(Authority::Usb(file)) => Some(file),
            None => None,
            _ => return Err("source data authority lost".into()),
        };
        self.program.with_resources(fs, self.uid, &self.path, compact, items)
            .map_err(String::from)
    }
}

/// One explicit Files action. Only the built-in, capability-free reader
/// may inspect the selected source before the digest has been verified.
#[cfg(feature = "desktop-usb-files")]
pub(crate) fn start_mounted_tcp(
    path: &str, source: Arc<dyn orbita_fs::FileSource>, uid: u32, fs: &mut MemoryVolume,
) -> Result<u32, String> {
    #[cfg(feature = "desktop-usb-profile")]
    let began = micros();
    #[cfg(feature = "desktop-tcp-meter")]
    crate::boot::packages::desktop::PAGE_METER.drain();
    let boot = crate::boot::packages::desktop::disk_source(fs, path)
        .map_err(|_| "mounted program unavailable")?;
    if !Arc::ptr_eq(&source, &boot) { return Err("mounted program changed".into()); }
    #[cfg(feature = "desktop-usb-tools")]
    if let Some((_, files)) = crate::boot::packages::desktop::tool_network_profile(
        path, source.range_len().ok_or("mounted program unavailable")?,
    ) {
        use orbita_compat::native::image::source::CompactFile;
        #[cfg(feature = "desktop-usb-profile")]
        let began = micros();
        let file = CompactFile::read(fs, uid, path, source, &boot)
            .map_err(|_| "cannot read selected program")?;
        return start_client(
            path, file.bytes(), &[], uid, fs, super::Admission::ToolNetwork(files),
            Authority::Usb(file),
            #[cfg(feature = "desktop-usb-profile")]
            Some((began, micros())),
        );
    }
    #[cfg(feature = "desktop-tcp-pages")]
    let check = match crate::boot::packages::desktop::page_receipt(path) {
        Some(receipt) => super::SourceTcp::begin_paged(path, source.clone(), receipt)?,
        None => super::SourceTcp::begin(path, source.clone())?,
    };
    #[cfg(not(feature = "desktop-tcp-pages"))]
    let check = super::SourceTcp::begin(path, source.clone())?;
    #[cfg(feature = "desktop-usb-profile")]
    let mut boundaries = [0; 2];
    #[cfg(all(feature = "desktop-source-reader-root", feature = "desktop-usb-profile"))]
    let mut completed = None;
    let program = crate::abi::foreign::source::desktop::open_file(
        fs, uid, path, source,
        #[cfg(feature = "desktop-usb-profile")]
        &mut boundaries,
        #[cfg(all(feature = "desktop-source-reader-root", feature = "desktop-usb-profile"))]
        &mut completed,
    )?;
    #[cfg(feature = "desktop-usb-profile")]
    let profile = Timing::disk(began, boundaries, micros(), program.system_bytes());
    #[cfg(all(feature = "desktop-source-reader-root", feature = "desktop-usb-profile"))]
    let profile = profile.with_private_reader(completed);
    #[cfg(feature = "desktop-tcp-reuse")]
    let check = {
        let mut check = check;
        check.retain_startup(&program, crate::ALLOCATOR.stats().free_bytes);
        check
    };
    let window = Window::Source {
        #[cfg(feature = "desktop-usb-profile")]
        profile: Some(Box::new(profile)),
        name: program.name().into(),
        pending: Some(Box::new(Pending { uid, path: path.into(), program, authority: None })),
    };
    super::enqueue(window, &[], uid, fs, super::Admission::Tcp(Box::new(check)))
}

#[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
pub(crate) fn start_mounted(
    path: &str, source: Arc<dyn orbita_fs::FileSource>, args: &[String], uid: u32,
    fs: &mut MemoryVolume, grant: Option<DesktopGrant>,
) -> Result<u32, String> {
    #[cfg(feature = "desktop-tcp-meter")]
    crate::boot::packages::desktop::PAGE_METER.drain();
    #[cfg(feature = "desktop-usb-profile")]
    let began = micros();
    #[cfg(feature = "desktop-usb-files")]
    if source.range_len().is_some_and(|len| len < orbita_compat::MAX_FILE) {
        use orbita_compat::native::image::source::CompactFile;
        let boot = crate::boot::packages::desktop::disk_source(fs, path)
            .map_err(|_| "bg: mounted program unavailable")?;
        let file = CompactFile::read(fs, uid, path, source, &boot)
            .map_err(|_| "bg: cannot read selected program")?;
        return start_client(
            path, file.bytes(), args, uid, fs,
            grant.map_or(super::Admission::Private, super::Admission::Folder),
            Authority::Usb(file),
            #[cfg(feature = "desktop-usb-profile")]
            Some((began, micros())),
        );
    }
    #[cfg(feature = "desktop-usb-profile")]
    let mut boundaries = [0; 2];
    #[cfg(all(feature = "desktop-source-reader-root", feature = "desktop-usb-profile"))]
    let mut completed = None;
    let program = crate::abi::foreign::source::desktop::open_file(
        fs, uid, path, source,
        #[cfg(feature = "desktop-usb-profile")]
        &mut boundaries,
        #[cfg(all(feature = "desktop-source-reader-root", feature = "desktop-usb-profile"))]
        &mut completed,
    )?;
    #[cfg(feature = "desktop-usb-crashpad")]
    let program = crate::abi::foreign::source::desktop::attach_crashpad(fs, uid, path, program)?;
    #[cfg(feature = "desktop-usb-profile")]
    let profile = Timing::disk(began, boundaries, micros(), program.system_bytes());
    #[cfg(all(feature = "desktop-source-reader-root", feature = "desktop-usb-profile"))]
    let profile = profile.with_private_reader(completed);
    // Preserve explicit arguments and ordinary launches in both comparisons.
    #[cfg(any(feature = "desktop-usb-jitless", feature = "desktop-usb-origin-jitless"))]
    let diagnostic = (args.is_empty() && compare_jitless(path, &program))
        .then(|| [String::from("--js-flags=--jitless")]);
    #[cfg(any(feature = "desktop-usb-jitless", feature = "desktop-usb-origin-jitless"))]
    let args = diagnostic.as_ref().map_or(args, |values| values.as_slice());
    let pid = queue_desktop(
        path, program, args, uid, fs, grant,
        #[cfg(feature = "desktop-usb-profile")]
        Some(Box::new(profile)),
    )?;
    #[cfg(any(feature = "desktop-usb-jitless", feature = "desktop-usb-origin-jitless"))]
    if diagnostic.is_some() {
        orbita_platform::log_record_fmt(format_args!("usb-jitless: pid={pid}"));
    }
    Ok(pid)
}

#[cfg(any(feature = "desktop-usb-jitless", feature = "desktop-usb-origin-jitless"))]
fn compare_jitless(path: &str, program: &SourceWindow) -> bool {
    #[cfg(feature = "desktop-usb-jitless")]
    if path.strip_prefix("/programs/") == Some(orbita_compat::native::image::source::crashpad::OWNER)
        && program.has_source_tool()
    {
        return true;
    }
    #[cfg(feature = "desktop-usb-origin-jitless")]
    if path == orbita_compat::native::image::source::origin::OWNER_PATH
        && program.origin_library().is_some()
    {
        return true;
    }
    false
}

#[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
fn queue_desktop(
    path: &str, program: SourceWindow, args: &[String], uid: u32, fs: &mut MemoryVolume,
    grant: Option<DesktopGrant>,
    #[cfg(feature = "desktop-usb-profile")] profile: Option<Box<Timing>>,
) -> Result<u32, String> {
    let window = Window::Source {
        #[cfg(feature = "desktop-usb-profile")]
        profile,
        name: program.name().into(),
        pending: Some(Box::new(Pending { uid, path: path.into(), program, authority: None })),
    };
    let pid = super::queue_window(window, args, uid, fs, grant)?;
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
        return queue_desktop(
            path, program, args, uid, fs, grant,
            #[cfg(feature = "desktop-usb-profile")]
            None,
        );
    }
    start_client(
        path, version, args, uid, fs,
        #[cfg(not(feature = "desktop-source-window"))]
        (system, disk),
        grant.map_or(super::Admission::Private, super::Admission::Folder),
        Authority::Home,
        #[cfg(feature = "desktop-usb-profile")]
        None,
    )
}

fn start_client(
    path: &str, version: Arc<Vec<u8>>, args: &[String], uid: u32, fs: &mut MemoryVolume,
    #[cfg(not(feature = "desktop-source-window"))]
    (system, disk): (&OrbitaDiskFs, &mut crate::disk::SystemDisk),
    access: super::Admission, authority: Authority,
    #[cfg(feature = "desktop-usb-profile")] compact: Option<(u64, u64)>,
) -> Result<u32, String> {
    // The clock and reader markers use the same clock as the first actual
    // snapshot. Charges for module verification and queueing stay separate.
    #[cfg(feature = "test-source-window")]
    let mut counters = (0, 0, 0);
    #[cfg(all(feature = "test-source-disk", not(feature = "desktop-source-window")))]
    let mut counts = None;
    let pid = launch(fs, uid, path, version, Request::Window(authority), |fs, entry, _records, authority| {
        let Launch::Linked(main) = entry else {
            return Err("bg: expected a linked Wayland client".into());
        };
        #[cfg(any(feature = "test-source-window", feature = "desktop-usb-profile"))]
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
        #[cfg(feature = "desktop-usb-tools")]
        let program = if matches!(&authority, Authority::Usb(_)) {
            crate::abi::foreign::source::desktop::attach_tool(fs, uid, path, program)?
        } else { program };
        #[cfg(feature = "desktop-usb-tools")]
        if matches!(&access, super::Admission::ToolNetwork(_))
            && (!matches!(&authority, Authority::Usb(_))
                || !program.has_source_tool() || !args.is_empty())
        {
            return Err("network launch requires its registered companion".into());
        }
        #[cfg(feature = "test-source-window")]
        { counters = (opened, micros(), program.system_bytes()); }
        #[cfg(all(feature = "test-source-disk", not(feature = "desktop-source-window")))]
        {
            counts = Some(program.disk_counts());
        }
        let window = Window::Source {
            #[cfg(feature = "desktop-usb-profile")]
            profile: compact.map(|(began, resident)| {
                let t = Timing::compact(began, resident, opened, micros(), program.system_bytes());
                #[cfg(feature = "desktop-source-reader-root")]
                let t = t.with_private_reader(_records.private_reader);
                Box::new(t)
            }),
            name: program.name().into(),
            pending: Some(Box::new(Pending {
                uid, path: path.into(), program, authority: Some(authority),
            })),
        };
        super::enqueue(window, args, uid, fs, access)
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
