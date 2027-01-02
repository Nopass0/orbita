//! Resolve an explicit large executable without consulting a registered package.
//! Only the authenticated reader and the selected application's private
//! process may inspect its bytes. Neither process inherits an SDK capability.
use super::{Arc, Input, LaunchRecords, MemoryVolume, Origin, Startup, String, Vec, execute, image, micros, source};
#[cfg(not(any(feature = "source-desktop-index", feature = "desktop-usb-index")))]
use crate::boot::packages::desktop::LIBRARIES;
#[cfg(not(any(feature = "source-desktop-index", feature = "desktop-usb-index")))]
use orbita_linux_abi::VOLUME_BYTES;
use orbita_linux_abi::{DesktopSystem, runtime::console::linked::SourceWindow};
use orbita_platform::log_record_fmt;

const READER: &str = "/sys/desktop-reader.orbimg";
static CODE: &[u8; 4116] = include_bytes!(concat!(env!("OUT_DIR"), "/desktop-reader.orbimg"));
const DENIED: &str = "bg: desktop program or libraries unavailable";

#[cfg(feature = "desktop-usb-origin")]
static ORIGIN_CODE: &[u8; 3921] = include_bytes!(concat!(env!("OUT_DIR"), "/origin-reader.orbimg"));
#[cfg(feature = "desktop-usb-origin")]
enum Checked {
    Standard(source::DiskImage),
    Private(source::origin::Program),
}

#[cfg(not(any(feature = "source-desktop-index", feature = "desktop-usb-index")))]
fn volume(fs: &MemoryVolume) -> Result<Arc<Vec<u8>>, String> {
    let meta = fs.metadata_literal_file(LIBRARIES).map_err(|_| DENIED)?;
    if meta.uid != 0 || meta.gid != 0 || meta.permissions.0 != 0o444
        || meta.size_bytes != VOLUME_BYTES as u64
    {
        return Err(DENIED.into());
    }
    fs.file_source(LIBRARIES).and_then(|handle| handle.load()).map_err(|_| DENIED.into())
}

#[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
fn indexed(
    fs: &MemoryVolume,
) -> Result<(Arc<dyn orbita_fs::FileSource>, Arc<Vec<u8>>), String> {
    let (archive, index) = crate::boot::packages::desktop::system_files(fs).map_err(|_| DENIED)?;
    let data = index.load().map_err(|_| DENIED)?;
    if archive.range_failed() || index.range_failed() {
        return Err(DENIED.into());
    }
    Ok((archive, data))
}

#[cfg(feature = "desktop-usb-extra")]
fn supplement(
    fs: &MemoryVolume,
) -> Option<(Arc<dyn orbita_fs::FileSource>, Arc<Vec<u8>>)> {
    let (archive, index) = crate::boot::packages::desktop::supplement_files(fs).ok()?;
    let bytes = index.load().ok()?;
    (!archive.range_failed() && !index.range_failed()).then_some((archive, bytes))
}

fn libraries(fs: &MemoryVolume) -> Result<(DesktopSystem, u64), String> {
    #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
    {
        let (archive, data) = indexed(fs)?;
        let loaded = micros();
        let system = orbita_linux_abi::DesktopArchive::new(archive, data)?;
        Ok((system.into(), loaded))
    }
    #[cfg(not(any(feature = "source-desktop-index", feature = "desktop-usb-index")))]
    {
        let data = volume(fs)?;
        let loaded = micros();
        Ok((DesktopSystem::new(data)?, loaded))
    }
}

fn same_system(
    fs: &MemoryVolume, _program: &SourceWindow, system: &Arc<Vec<u8>>,
) -> Result<(), String> {
    #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
    {
        #[cfg(feature = "desktop-usb-extra")]
        if let Some(expected) = _program.application_supplement() {
            let (archive, index) = supplement(fs).ok_or(DENIED)?;
            if !Arc::ptr_eq(&archive, expected.archive()) || !Arc::ptr_eq(&index, expected.index()) {
                return Err(DENIED.into());
            }
        }
        let (archive, index) = indexed(fs)?;
        if !Arc::ptr_eq(&archive, _program.application_archive().ok_or(DENIED)?)
            || !Arc::ptr_eq(&index, system)
        {
            return Err(DENIED.into());
        }
    }
    #[cfg(not(any(feature = "source-desktop-index", feature = "desktop-usb-index")))]
    if !Arc::ptr_eq(&volume(fs)?, system) {
        return Err(DENIED.into());
    }
    Ok(())
}

#[cfg(feature = "test-source-desktop-volume")]
fn report_volume(_program: &SourceWindow, _reused: bool) {
    #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
    if let Some(index) = _program.application_system() {
        log_record_fmt(format_args!("desktop-volume: verified_index={}", index.len()));
    }
    #[cfg(all(feature = "test-source-desktop-volume", not(any(feature = "source-desktop-index", feature = "desktop-usb-index"))))]
    log_record_fmt(format_args!("desktop-volume: verified_transfer={_reused}"));
}

pub(crate) fn recheck(
    fs: &mut MemoryVolume, uid: u32, path: &str, program: &SourceWindow, system: &Arc<Vec<u8>>,
) -> Result<(), String> {
    #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
    if let Some(file) = program.disk_source() {
        check_file(fs, uid, path, file)?;
        #[cfg(feature = "desktop-usb-origin")]
        match (crate::boot::packages::desktop::program_origin(fs, uid, path, file)
                .map_err(|_| DENIED)?, program.origin_library()) {
            (None, None) => {}
            (Some(pair), Some(library)) if Arc::ptr_eq(pair.library(), library) => {
                #[cfg(feature = "desktop-usb-origin-addon")]
                match (pair.addon(), program.origin_addon()) {
                    (Some(installed), Some(queued)) if Arc::ptr_eq(installed, queued) => {}
                    _ => return Err(DENIED.into()),
                }
            }
            _ => return Err(DENIED.into()),
        }
        return same_system(fs, program, system);
    }
    source::authorize_desktop(fs, uid, path, program.resident_version()?).map_err(|_| DENIED)?;
    same_system(fs, program, system)
}

fn read_plan(
    uid: u32, input: Input, size: usize, began: u64,
) -> Result<(u32, i32, orbita_compat::native::Console), String> {
    read_using(CODE, uid, input, size, began)
}

fn read_using(
    code: &'static [u8], uid: u32, input: Input, size: usize, began: u64,
) -> Result<(u32, i32, orbita_compat::native::Console), String> {
    let reader = image::read(code).map_err(|_| DENIED)?;
    #[cfg(any(feature = "test-source-high-page", feature = "desktop-source-reader-root"))]
    let reader = reader.into_sparse_reader().map_err(|_| DENIED)?;
    let mut startup = Startup::new(READER, [], [])?.with_identity(uid, uid);
    startup.bounding_capabilities = 0;
    let pid = startup.pid;
    let mut stack = [0; 2];
    let mut records = LaunchRecords::default();
    let (status, console) = execute(
        &reader, startup, Origin::Reader(input, &mut stack),
        None, None, Some(&mut records),
    )?.ok_or(DENIED)?;
    let extra = console.source_extra_bytes();
    let stopped = micros();
    records.flush();
    #[cfg(all(feature = "desktop-source-reader-root", feature = "desktop-usb-profile"))]
    if status == 0 && records.private_reader != Some(pid) {
        return Err(DENIED.into());
    }
    if cfg!(feature = "test-kit") {
        log_record_fmt(format_args!(
            "desktop-reader: pid={pid} status={status} bytes={} metadata={extra} begin_us={began} stopped_us={stopped}",
            size,
        ));
    }
    Ok((pid, status, console))
}

/// Select only a pinned child of this exact compact parent. The child
/// reader is the same one-shot, capability-free desktop reader. Its special
/// import set is accepted only by the tool gate and the existing system.
#[cfg(feature = "desktop-usb-tools")]
pub(crate) fn attach_tool(
    fs: &mut MemoryVolume, uid: u32, path: &str, program: SourceWindow,
) -> Result<SourceWindow, String> {
    let selected = crate::boot::packages::desktop::program_tool(
        fs, uid, path, program.resident_version()?,
    ).map_err(|_| "source tool parent unavailable")?;
    let Some((name, source)) = selected else { return Ok(program) };
    let size = source.range_len().ok_or(DENIED)?;
    let (_pid, status, console) = read_plan(uid, Input::Disk(source.clone()), size, micros())?;
    #[cfg(feature = "desktop-usb-outcome")]
    log_record_fmt(format_args!(
        "desktop-source: tool reader={_pid} status={status} bytes={size}",
    ));
    let (image, _) = console.desktop_tool_launch(status)
        .map_err(|_| "source tool reader refused")?;
    if source.range_failed() || !Arc::ptr_eq(&source, image.source()) {
        return Err(DENIED.into());
    }
    program.with_source_tool(fs, uid, path, name, image, crate::source_system::files()?)
        .map_err(String::from)
}

// Only the independently verified sibling of this exact installation
// is passed through the standard reader. Execution still requires execve.
#[cfg(feature = "desktop-usb-origin-reporter")]
fn attach_origin_reporter(
    fs: &mut MemoryVolume, uid: u32, path: &str, program: SourceWindow,
    pair: &source::origin::Pair,
) -> Result<SourceWindow, String> {
    let source = pair.reporter().ok_or(DENIED)?.clone();
    let size = source.range_len().ok_or(DENIED)?;
    let extra = program.application_supplement().ok_or(DENIED)?;
    let (_pid, status, console) = read_plan(uid, Input::Disk(source.clone()), size, micros())?;
    let child = console.desktop_origin_reporter_launch(status, pair, extra)
        .map_err(|_| "private reporter reader refused")?;
    let version = program.disk_source().ok_or(DENIED)?;
    let installed = crate::boot::packages::desktop::program_origin(fs, uid, path, version)
        .map_err(|_| DENIED)?.ok_or(DENIED)?;
    if !core::ptr::eq(installed, pair) || !Arc::ptr_eq(&source, child.image().source()) {
        return Err(DENIED.into());
    }
    program.with_origin_reporter(fs, uid, path, child).map_err(String::from)
}

// The large, page-verified browser uses the same selected supplemental
// archive for its private child. No compact runtime is opened or mounted.
#[cfg(feature = "desktop-usb-crashpad")]
pub(crate) fn attach_crashpad(
    fs: &mut MemoryVolume, uid: u32, path: &str, program: SourceWindow,
) -> Result<SourceWindow, String> {
    let version = program.disk_source().ok_or(DENIED)?;
    let selected = crate::boot::packages::desktop::program_crashpad(fs, uid, path, version)
        .map_err(|_| "source tool parent unavailable")?;
    let Some((name, source)) = selected else { return Ok(program) };
    let extra = program.application_supplement().ok_or(DENIED)?;
    let size = source.range_len().ok_or(DENIED)?;
    let (_pid, status, console) = read_plan(uid, Input::Disk(source.clone()), size, micros())?;
    #[cfg(feature = "desktop-usb-outcome")]
    log_record_fmt(format_args!(
        "desktop-source: tool reader={_pid} status={status} bytes={size}",
    ));
    let child = console.desktop_crashpad_launch(status, extra)
        .map_err(|_| "source tool reader refused")?;
    if source.range_failed() || !Arc::ptr_eq(&source, child.image().source()) {
        return Err(DENIED.into());
    }
    check_file(fs, uid, path, version)?;
    program.with_crashpad(fs, uid, path, name, child).map_err(String::from)
}

#[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
fn check_file(
    fs: &mut MemoryVolume, uid: u32, path: &str, source: &Arc<dyn orbita_fs::FileSource>,
) -> Result<(), String> {
    let current = source::desktop_source(fs, uid, path).map_err(|_| DENIED)?;
    let boot = crate::boot::packages::desktop::disk_source(fs, path).map_err(|_| DENIED)?;
    if !Arc::ptr_eq(source, &boot) || !Arc::ptr_eq(&boot, &current) || source.range_failed() {
        return Err(DENIED.into());
    }
    Ok(())
}

/// The boot disk holds only this version. No prior full-file read, plan
/// cache, path reopening or registered application is permitted here.
#[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
pub(crate) fn open_file(
    fs: &mut MemoryVolume, uid: u32, path: &str, version: Arc<dyn orbita_fs::FileSource>,
    #[cfg(feature = "desktop-usb-profile")] boundaries: &mut [u64; 2],
    #[cfg(all(feature = "desktop-source-reader-root", feature = "desktop-usb-profile"))]
    completed: &mut Option<u32>,
) -> Result<SourceWindow, String> {
    let began = micros();
    check_file(fs, uid, path, &version)?;
    let size = version.range_len().ok_or(DENIED)?;
    let name = path.rsplit('/').next().ok_or(DENIED)?;
    crate::boot::packages::desktop::report("begin", began, name);
    #[cfg(feature = "desktop-usb-origin")]
    let private = crate::boot::packages::desktop::program_origin(fs, uid, path, &version)
        .map_err(|_| DENIED)?;
    #[cfg(feature = "desktop-usb-origin")]
    let code: &[u8] = if private.is_some() { ORIGIN_CODE } else { CODE };
    #[cfg(not(feature = "desktop-usb-origin"))]
    let code: &[u8] = CODE;
    let (pid, status, console) = read_using(code, uid, Input::Disk(version.clone()), size, began)?;
    #[cfg(feature = "desktop-usb-extra")]
    let extra = || {
        let (archive, index) = supplement(fs)?;
        source::DesktopSupplement::new(archive, index).ok()
    };
    #[cfg(feature = "desktop-usb-origin")]
    let admitted = match private {
        Some(pair) => console.desktop_origin_launch(status, pair, extra().ok_or(DENIED)?)
            .map(|(image, prefix)| (Checked::Private(image), prefix)),
        None => console.desktop_disk_with_supplement(status, extra)
            .map(|(image, prefix)| (Checked::Standard(image), prefix)),
    };
    #[cfg(all(feature = "desktop-usb-extra", not(feature = "desktop-usb-origin")))]
    let admitted = console.desktop_disk_with_supplement(status, extra);
    #[cfg(not(feature = "desktop-usb-extra"))]
    let admitted = console.desktop_disk_launch(status);
    let (image, prefix) = admitted.map_err(|_| {
        crate::boot::packages::desktop::report("refused", micros(), name);
        DENIED
    })?;
    #[cfg(feature = "desktop-usb-origin")]
    let bound = image;
    #[cfg(feature = "desktop-usb-origin")]
    let image = match &bound {
        Checked::Standard(file) => file,
        Checked::Private(program) => program.image(),
    };
    if !Arc::ptr_eq(image.source(), &version) {
        return Err(DENIED.into());
    }
    check_file(fs, uid, path, &version)?;
    let imports = image.imports();
    let regions = image.spans().len();
    let checked = micros();
    crate::boot::packages::desktop::report("checked", checked, name);
    let (system, loaded) = libraries(fs)?;
    #[cfg(feature = "test-source-desktop-volume")]
    let reused = system.reused_transfer();
    #[cfg(feature = "desktop-usb-origin")]
    let program = match bound {
        Checked::Standard(file) => SourceWindow::application_file(file, path, system)?,
        Checked::Private(private) => SourceWindow::application_origin(private, path, system)?,
    };
    #[cfg(not(feature = "desktop-usb-origin"))]
    let program = SourceWindow::application_file(image, path, system)?;
    #[cfg(feature = "desktop-usb-origin-reporter")]
    let program = match private {
        Some(pair) => attach_origin_reporter(fs, uid, path, program, pair)?,
        None => program,
    };
    #[cfg(feature = "desktop-usb-profile")]
    { *boundaries = [checked, loaded]; }
    #[cfg(all(feature = "desktop-source-reader-root", feature = "desktop-usb-profile"))]
    { *completed = Some(pid); }
    if cfg!(feature = "test-kit") {
        log_record_fmt(format_args!(
            "desktop-source: reader={pid} prefix={prefix} regions={regions} imports={imports} system_bytes={} checked_us={checked} loaded_us={loaded} ready_us={}",
            program.system_bytes(), micros(),
        ));
    }
    #[cfg(feature = "test-source-desktop-volume")]
    report_volume(&program, reused);
    Ok(program)
}

pub(crate) fn open(
    fs: &mut MemoryVolume, uid: u32, path: &str, version: Arc<Vec<u8>>,
) -> Result<SourceWindow, String> {
    let began = micros();
    source::authorize_desktop(fs, uid, path, &version).map_err(|_| DENIED)?;
    let (pid, status, console) = read_plan(uid, Input::Desktop(version.clone()), version.len(), began)?;
    console.desktop_launch(status, |image, prefix| {
        if !Arc::ptr_eq(&image.version(), &version) {
            return Err(String::from(DENIED));
        }
        source::authorize_desktop(fs, uid, path, &version).map_err(|_| DENIED)?;
        let imports = image.imports();
        let regions = image.regions();
        let checked = micros();
        let (system, loaded) = libraries(fs)?;
        #[cfg(feature = "test-source-desktop-volume")]
        let reused = system.reused_transfer();
        let program = SourceWindow::application(image, path, system)?;
        if cfg!(feature = "test-kit") {
            log_record_fmt(format_args!(
                "desktop-source: reader={pid} prefix={prefix} regions={regions} imports={imports} system_bytes={} checked_us={checked} loaded_us={loaded} ready_us={}",
                program.system_bytes(), micros(),
            ));
        }
        #[cfg(feature = "test-source-desktop-volume")]
        report_volume(&program, reused);
        Ok(program)
    }).map_err(|_| "bg: unsupported desktop program")?
}
