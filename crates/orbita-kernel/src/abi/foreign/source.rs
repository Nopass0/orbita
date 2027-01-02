//! A one-shot, pinned user-mode reader. Its process is retired before
//! any client page is installed and never receives the caller's authority.
use super::{Arc, LaunchRecords, Origin, Startup, String, Vec, execute};
use orbita_compat::native::image::{self, source};
use orbita_fs::MemoryVolume;
#[cfg(not(feature = "embedded-source"))]
use sha2::{Digest, Sha256};

// The embedded reader is part of the verified kernel. It remains data
// until the ordinary v2 loader copies its text into a private user RX page.
#[cfg(feature = "embedded-source")]
static EMBEDDED: &[u8; source::READER_BYTES] = include_bytes!(concat!(env!("OUT_DIR"), "/source-reader.orbimg"));
#[cfg(feature = "embedded-source")]
const READER: &str = "/sys/source-reader.orbimg";
#[cfg(not(feature = "embedded-source"))]
const READER: &str = "/pkg/source-reader.orbimg";
const DENIED: &str = "run: executable or user-mode reader unavailable";

/// A reader always owns the precise version it is allowed to inspect.
/// Its profile is selected by the launcher before the ring transition.
pub(super) enum Input {
    Command(Arc<Vec<u8>>),
    #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
    Window(Arc<Vec<u8>>),
    #[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
    Desktop(Arc<Vec<u8>>),
    #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
    Disk(Arc<dyn orbita_fs::FileSource>),
}

#[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
pub(crate) mod desktop;

/// Sample the same guest clock at shell dispatch and at user entry.
#[cfg(any(feature = "test-source-plan", feature = "desktop-usb-files"))]
pub(crate) fn micros() -> u64 {
    (crate::gui::now_s() * 1_000_000.) as u64
}

/// The user-facing file and its original authority always travel together.
/// A boot file can never fall back to home lookup or a package alias.
pub(crate) enum Authority {
    Home,
    #[cfg(feature = "desktop-usb-files")]
    Usb(source::CompactFile),
}

impl Authority {
    pub(crate) fn check(
        &self, fs: &mut MemoryVolume, uid: u32, path: &str, version: &Arc<Vec<u8>>,
    ) -> Result<(), &'static str> {
        match self {
            Self::Home => source::authorize(fs, uid, path, version),
            #[cfg(feature = "desktop-usb-files")]
            Self::Usb(file) => {
                let boot = crate::boot::packages::desktop::disk_source(fs, path)
                    .map_err(|_| DENIED)?;
                file.authorize(fs, uid, path, version, &boot)
            }
        }.map_err(|_| DENIED)
    }
}

/// The kernel caller selects the destination before consulting the file.
/// A foreground command can never take a USB window's authority.
pub(crate) enum Request {
    Command,
    #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
    Window(Authority),
}

pub(crate) fn launch<T>(
    fs: &mut MemoryVolume,
    uid: u32,
    path: &str,
    version: Arc<Vec<u8>>,
    request: Request,
    run: impl FnOnce(&mut MemoryVolume, source::Launch<'_>, &mut LaunchRecords, Authority) -> Result<T, String>,
) -> Result<T, String> {
    #[cfg(feature = "test-source-plan")]
    let begin = micros();
    let (authority, input) = match request {
        Request::Command => (Authority::Home, Input::Command(version.clone())),
        #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
        Request::Window(authority) => (authority, Input::Window(version.clone())),
    };
    authority.check(fs, uid, path, &version)?;
    #[cfg(feature = "test-source-plan")]
    let checked = micros();
    #[cfg(not(feature = "embedded-source"))]
    let external = {
        // Like EMBEDDED, check the complete container. image::read and
        // reader_address_space separately constrain the single RX page.
        if fs.stat_path(READER).map_err(|_| DENIED)?.size_bytes != source::READER_BYTES as u64 {
            return Err(DENIED.into());
        }
        let bytes = fs.file_version(READER).map_err(|_| DENIED)?;
        if bytes.len() != source::READER_BYTES || Sha256::digest(&**bytes)[..] != source::READER_DIGEST {
            return Err(DENIED.into());
        }
        bytes
    };
    #[cfg(not(feature = "embedded-source"))]
    let bytes = external.as_slice();
    #[cfg(feature = "embedded-source")]
    let bytes = EMBEDDED.as_slice();
    let reader = image::read(bytes).map_err(|_| DENIED)?;
    // Both delivery paths authenticate the complete original v2 image.
    // Only this reader is position independent. Never rebase the client.
    #[cfg(any(feature = "test-source-high-page", feature = "desktop-source-reader-root", feature = "command-source"))]
    let reader = if cfg!(any(feature = "test-source-high-page", feature = "desktop-source-reader-root"))
        || matches!(&input, Input::Command(_))
    {
        reader.into_sparse_reader().map_err(|_| DENIED)?
    } else {
        reader
    };
    let mut startup = Startup::new(READER, [], [])?.with_identity(uid, uid);
    startup.bounding_capabilities = 0;
    #[cfg(feature = "test-source-plan")]
    let pid = startup.pid;
    #[cfg(feature = "test-source-plan")]
    let opened = micros();
    let mut stack = [0; 2];
    let mut records = LaunchRecords::default();
    let (status, console) = execute(
        &reader, startup, Origin::Reader(input, &mut stack), None, None, Some(&mut records),
    )?.ok_or(DENIED)?;
    #[cfg(feature = "test-source-plan")]
    let finished = micros();
    #[cfg(feature = "test-source-plan")]
    let extra = console.source_extra_bytes();
    console.source_launch(status, |image, used| {
        #[cfg(not(feature = "test-source-plan"))]
        let _ = used;
        if !Arc::ptr_eq(&image.version(), &version) {
            return Err(DENIED.into());
        }
        authority.check(fs, uid, path, &version)?;
        #[cfg(feature = "test-source-plan")]
        let spans = image.regions();
        #[cfg(feature = "test-source-plan")]
        let ready = micros();
        let result = run(fs, image, &mut records, authority);
        #[cfg(feature = "test-source-plan")]
        {
            // Also drain on admission failure, before printing the summary.
            records.flush();
            #[cfg(feature = "test-source-direct-root")]
            records.summary(format_args!(
                "source-root: pid={pid} tables={} supervisor_2m={}",
                orbita_mm::paging::DirectRoot::TABLE_COUNT,
                crate::paging_setup::APP_REGION_SIZE as u64 / orbita_mm::paging::PAGE_SIZE_2M,
            ));
            // The first-enter marker is taken immediately before enter_ring3.
            // Drain after the command stops or the desktop owns the complete plan.
            records.summary(format_args!(
                "native: source reader_pid={pid} bytes={} header_bytes={used} regions={spans} begin_us={begin} access_us={} reader_open_us={} reader_run_us={} check_us={} ready_us={ready}",
                version.len(),
                checked.saturating_sub(begin),
                opened.saturating_sub(checked),
                finished.saturating_sub(opened),
                ready.saturating_sub(finished),
            ));
            if extra != 0 {
                records.summary(format_args!(
                    "source-extra: pid={pid} bytes={extra}",
                ));
            }
            let [committed, initial] = stack;
            records.summary(format_args!(
                "source-stack: pid={pid} committed_bytes={committed} initial_bytes={initial} free_bytes={}",
                committed - initial,
            ));
            #[cfg(feature = "test-source-high-page")]
            records.summary(format_args!(
                "source-code: pid={pid} sparse_rx_bytes={}", reader.regions()[0].length(),
            ));
            #[cfg(feature = "embedded-source")]
            records.summary(format_args!(
                "source-reader: pid={pid} embedded_bytes={}", bytes.len(),
            ));
        }
        result
    }).map_err(|_| "run: unsupported x64 source or invalid mapping")?
}
