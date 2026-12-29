//! Resolve an explicit large executable without consulting a registered package.
//! Only the authenticated reader and the selected application's private
//! process may inspect its bytes. Neither process inherits an SDK capability.
use super::{Arc, Input, LaunchRecords, MemoryVolume, Origin, Startup, String, Vec, execute, image, micros, source};
use crate::boot::packages::desktop::LIBRARIES;
use orbita_linux_abi::{DesktopSystem, VOLUME_BYTES, runtime::console::linked::SourceWindow};
use orbita_platform::log_record_fmt;

const READER: &str = "/sys/desktop-reader.orbimg";
static CODE: &[u8; 3300] = include_bytes!(concat!(env!("OUT_DIR"), "/desktop-reader.orbimg"));
const DENIED: &str = "bg: desktop program or libraries unavailable";

fn volume(fs: &MemoryVolume) -> Result<Arc<Vec<u8>>, String> {
    let meta = fs.metadata_literal_file(LIBRARIES).map_err(|_| DENIED)?;
    if meta.uid != 0 || meta.gid != 0 || meta.permissions.0 != 0o444
        || meta.size_bytes != VOLUME_BYTES as u64
    {
        return Err(DENIED.into());
    }
    fs.file_source(LIBRARIES).and_then(|handle| handle.load()).map_err(|_| DENIED.into())
}

pub(crate) fn recheck(
    fs: &mut MemoryVolume, uid: u32, path: &str, program: &SourceWindow, system: &Arc<Vec<u8>>,
) -> Result<(), String> {
    source::authorize_desktop(fs, uid, path, &program.version()).map_err(|_| DENIED)?;
    if !Arc::ptr_eq(&volume(fs)?, system) {
        return Err(DENIED.into());
    }
    Ok(())
}

pub(crate) fn open(
    fs: &mut MemoryVolume, uid: u32, path: &str, version: Arc<Vec<u8>>,
) -> Result<SourceWindow, String> {
    let began = micros();
    source::authorize_desktop(fs, uid, path, &version).map_err(|_| DENIED)?;
    let reader = image::read(CODE).map_err(|_| DENIED)?;
    #[cfg(feature = "test-source-high-page")]
    let reader = reader.into_sparse_reader().map_err(|_| DENIED)?;
    let mut startup = Startup::new(READER, [], [])?.with_identity(uid, uid);
    startup.bounding_capabilities = 0;
    let pid = startup.pid;
    let mut stack = [0; 2];
    let mut records = LaunchRecords::default();
    let (status, console) = execute(
        &reader, startup, Origin::Reader(Input::Desktop(version.clone()), &mut stack),
        None, None, Some(&mut records),
    )?.ok_or(DENIED)?;
    let extra = console.source_extra_bytes();
    let stopped = micros();
    records.flush();
    log_record_fmt(format_args!(
        "desktop-reader: pid={pid} status={status} bytes={} metadata={extra} begin_us={began} stopped_us={stopped}",
        version.len(),
    ));
    console.desktop_launch(status, |image, prefix| {
        if !Arc::ptr_eq(&image.version(), &version) {
            return Err(String::from(DENIED));
        }
        source::authorize_desktop(fs, uid, path, &version).map_err(|_| DENIED)?;
        let imports = image.imports();
        let regions = image.regions();
        let checked = micros();
        let data = volume(fs)?;
        let loaded = micros();
        let system = DesktopSystem::new(data)?;
        let program = SourceWindow::application(image, path, system)?;
        log_record_fmt(format_args!(
            "desktop-source: reader={pid} prefix={prefix} regions={regions} imports={imports} system_bytes={} checked_us={checked} loaded_us={loaded} ready_us={}",
            program.system_bytes(), micros(),
        ));
        Ok(program)
    }).map_err(|_| "bg: unsupported desktop program")?
}
