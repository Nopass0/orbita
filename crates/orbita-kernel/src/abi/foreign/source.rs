//! A one-shot, pinned user-mode reader. Its process is retired before
//! any client page is installed and never receives the caller's authority.
use super::{Arc, LaunchRecords, Origin, Startup, String, Vec, execute};
use orbita_compat::native::image::{self, source};
use orbita_fs::MemoryVolume;
use orbita_shell::ConsoleOutput;
#[cfg(not(feature = "test-source-embedded"))]
use sha2::{Digest, Sha256};

// Only the measured profile links this immutable object. It remains data
// until the ordinary v2 loader copies its text into a private user RX page.
#[cfg(feature = "test-source-embedded")]
static EMBEDDED: &[u8; 2537] = include_bytes!(concat!(env!("OUT_DIR"), "/source-reader.orbimg"));
#[cfg(feature = "test-source-embedded")]
const READER: &str = "/sys/source-reader.orbimg";
#[cfg(not(feature = "test-source-embedded"))]
const READER: &str = "/pkg/source-reader.orbimg";
const DENIED: &str = "run: executable or user-mode reader unavailable";

/// Sample the same guest clock at shell dispatch and at user entry.
pub(crate) fn micros() -> u64 {
    (crate::gui::now_s() * 1_000_000.) as u64
}

pub(crate) fn launch(
    fs: &mut MemoryVolume,
    uid: u32,
    path: &str,
    version: Arc<Vec<u8>>,
    run: impl FnOnce(&mut MemoryVolume, source::Launch<'_>, &mut LaunchRecords) -> Result<ConsoleOutput, String>,
) -> Result<ConsoleOutput, String> {
    let begin = micros();
    source::authorize(fs, uid, path, &version).map_err(|_| DENIED)?;
    let checked = micros();
    #[cfg(not(feature = "test-source-embedded"))]
    let external = {
        if fs.stat_path(READER).map_err(|_| DENIED)?.size_bytes > 4096 {
            return Err(DENIED.into());
        }
        let bytes = fs.file_version(READER).map_err(|_| DENIED)?;
        if Sha256::digest(&**bytes)[..] != source::READER_DIGEST {
            return Err(DENIED.into());
        }
        bytes
    };
    #[cfg(not(feature = "test-source-embedded"))]
    let bytes = external.as_slice();
    #[cfg(feature = "test-source-embedded")]
    let bytes = EMBEDDED.as_slice();
    let reader = image::read(bytes).map_err(|_| DENIED)?;
    // Both delivery paths authenticate the complete original v2 image.
    // Only this reader is position independent. Never rebase the client.
    #[cfg(feature = "test-source-high-page")]
    let reader = reader.into_sparse_reader().map_err(|_| DENIED)?;
    let mut startup = Startup::new(READER, [], [])?.with_identity(uid, uid);
    startup.bounding_capabilities = 0;
    let pid = startup.pid;
    let opened = micros();
    let mut stack = [0; 2];
    let mut records = LaunchRecords::default();
    let (status, console) = execute(
        &reader, startup, Origin::Reader(version.clone(), &mut stack), None, None, Some(&mut records),
    )?.ok_or(DENIED)?;
    let finished = micros();
    let extra = console.source_extra_bytes();
    console.source_launch(status, |image, used| {
        if !Arc::ptr_eq(&image.version(), &version) {
            return Err(DENIED.into());
        }
        source::authorize(fs, uid, path, &version).map_err(|_| DENIED)?;
        let spans = image.regions();
        let ready = micros();
        let result = run(fs, image, &mut records);
        // Also drain on admission failure, before printing the summary.
        records.flush();
        #[cfg(feature = "test-source-direct-root")]
        orbita_platform::log_record_fmt(format_args!(
            "source-root: pid={pid} tables={} supervisor_2m={}",
            orbita_mm::paging::DirectRoot::TABLE_COUNT,
            crate::paging_setup::APP_REGION_SIZE as u64 / orbita_mm::paging::PAGE_SIZE_2M,
        ));
        // The first-enter marker is taken immediately before enter_ring3.
        // Print the component timings only after the original command stops.
        orbita_platform::log_record_fmt(format_args!(
            "native: source reader_pid={pid} bytes={} header_bytes={used} regions={spans} begin_us={begin} access_us={} reader_open_us={} reader_run_us={} check_us={} ready_us={ready}",
            version.len(),
            checked.saturating_sub(begin),
            opened.saturating_sub(checked),
            finished.saturating_sub(opened),
            ready.saturating_sub(finished),
        ));
        if extra != 0 {
            orbita_platform::log_record_fmt(format_args!(
                "source-extra: pid={pid} bytes={extra}",
            ));
        }
        let [committed, initial] = stack;
        orbita_platform::log_record_fmt(format_args!(
            "source-stack: pid={pid} committed_bytes={committed} initial_bytes={initial} free_bytes={}",
            committed - initial,
        ));
        #[cfg(feature = "test-source-high-page")]
        orbita_platform::log_record_fmt(format_args!(
            "source-code: pid={pid} sparse_rx_bytes={}", reader.regions()[0].length(),
        ));
        #[cfg(feature = "test-source-embedded")]
        orbita_platform::log_record_fmt(format_args!(
            "source-reader: pid={pid} embedded_bytes={}", bytes.len(),
        ));
        result
    }).map_err(|_| "run: unsupported x64 source or invalid mapping")?
}
