//! Связь оболочки с системой: файлы, команды, сведения об устройстве.
//!
//! Оболочка не знает, где она запущена. Всё системное — через трейт
//! [`SystemPort`]:
//!
//! * в ядре его реализует [`ShellPort`] поверх настоящих `orbita-shell` и
//!   `orbita-fs` (тот же shell, что и в консоли ОС: пайпы, перенаправления,
//!   `pkg`, `ping`, скрипты);
//! * в эмуляторе — тот же [`ShellPort`] с засеянным томом в памяти, так
//!   что терминал и проводник ведут себя одинаково в обоих мирах.

extern crate alloc;

mod file_snapshot;
#[cfg(feature = "source-window")]
pub mod source_window;
pub mod vpn;
/// Bounded document-worker messages and cancellation.
pub mod script;
pub mod nearby;
#[cfg(feature = "test-kit")]
pub mod bluetooth;
pub use file_snapshot::FileSnapshot;
pub use orbita_web::network::MeasureProgress;
pub(crate) use file_snapshot::ReadFault;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
/// A bounded request body with a validated HTTP Content-Type.
pub use orbita_web::socket::{Event as WebSocketEvent, Send as WebSocketSend};
pub use orbita_web::{BrowserClient as HttpClient, BrowserRequest as HttpRequest, ByteRange as HttpRange, Post as HttpPost};

/// Content identifier and immutable 96×60 BGRA image shared by preview clients.
pub type Thumbnail = (usize, alloc::sync::Arc<crate::gfx::bitmap::BitmapWallpaper>);

/// Decode a bounded image with the same orientation and colors as Photos.
/// For files without a format signature use [decode_file_thumbnail].
pub fn decode_thumbnail(bytes: &[u8]) -> Option<Thumbnail> {
    decode_file_thumbnail("", bytes)
}

/// Decode a local file preview. The extension is consulted only for TGA.
pub fn decode_file_thumbnail(path: &str, bytes: &[u8]) -> Option<Thumbnail> {
    let tga = path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("tga"));
    crate::gfx::bitmap::photos::decode_card(bytes, tga)
}

/// A single in-flight decode. Dropping a ticket discards the result.
pub trait ThumbnailTicket<T = Thumbnail> {
    /// Return a ready preview or a permanent decode failure, without waiting.
    fn poll(&mut self) -> core::task::Poll<Option<T>>;
}

/// One bounded request. Busy workers never cause a synchronous retry on the UI thread.
pub enum ThumbnailRequest<T = Thumbnail> {
    /// No worker is currently available. Retry from an idle frame.
    Busy,
    /// The port took ownership of a bounded snapshot.
    Pending(Box<dyn ThumbnailTicket<T>>),
    /// Finished, including a negative cache entry for an invalid or missing file.
    Ready(Option<T>),
}

/// Poll one slice on machines that have no dedicated extension worker.
/// Dropping this ticket immediately cancels any future execution.
pub fn cooperative_module(task: orbita_modules::Task)
    -> ThumbnailRequest<Result<orbita_modules::Candidate, orbita_modules::Error>>
{
    struct Ticket(orbita_modules::Job);
    impl ThumbnailTicket<Result<orbita_modules::Candidate, orbita_modules::Error>> for Ticket {
        fn poll(&mut self) -> core::task::Poll<Option<Result<orbita_modules::Candidate, orbita_modules::Error>>> {
            self.0.step().map(Some)
        }
    }
    ThumbnailRequest::Pending(Box::new(Ticket(task.begin())))
}

/// Запись каталога для проводника.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    /// Имя.
    pub name: String,
    /// Каталог ли это.
    pub is_dir: bool,
    /// Размер в байтах (для каталогов 0).
    pub size: u64,
}

/// Сведения о системе (окно «Монитор», `about`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SysInfo {
    /// Название ОС.
    pub os: String,
    /// Где запущена: «QEMU x86_64 (UEFI)», «Эмулятор Orbita (wgpu)».
    pub machine: String,
    /// Число логических процессоров.
    pub cpus: u32,
    /// Память (строкой, уже отформатирована).
    pub memory: String,
    /// Видеоадаптер.
    pub gpu: String,
    /// Активный рендерер: «GPU · Vulkan», «программный».
    pub renderer: String,
    /// Имя узла.
    pub hostname: String,
}

/// Результат выполнения строки shell'а.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ExecOutput {
    /// Строки вывода.
    pub lines: Vec<String>,
    /// Команда попросила очистить экран (`clear`).
    pub clear: bool,
    /// Код возврата.
    pub status: u32,
}

/// A terminal turn can yield a pending question instead of a final status.
/// Only the originating tab keeps this non-clonable continuation.
#[cfg(feature = "system")]
pub type TerminalOutput = (ExecOutput, Option<Box<orbita_shell::Question>>);

/// Локальное время для часов верхней панели.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct WallClock {
    /// Gregorian year of the local RTC.
    pub year: i32,
    /// Second of minute.
    pub second: u8,
    /// Часы 0–23.
    pub hour: u8,
    /// Минуты.
    pub minute: u8,
    /// День недели 0 = понедельник.
    pub weekday: u8,
    /// День месяца 1–31.
    pub day: u8,
    /// Месяц 1–12.
    pub month: u8,
}

/// Short-lived display clock for a single UI loop. Independent of the platform
/// timestamps used by networking, file operations and the native application ABI.
#[derive(Default)]
pub struct DisplayClock(core::cell::Cell<Option<(f64, WallClock)>>);

impl DisplayClock {
    /// Share a single RTC read between the panel, calendar and appearance
    /// controls for up to 100 ms. A backward or invalid timer bypasses caching.
    pub fn sample(&self, now: f64, read: impl FnOnce() -> WallClock) -> WallClock {
        if now > 0.0 && now.is_finite() {
            if let Some((start, value)) = self.0.get() && (0.0..0.1).contains(&(now - start)) {
                return value;
            }
            let value=read();
            self.0.set(Some((now,value)));
            value
        } else {
            self.0.set(None);
            read()
        }
    }
}

#[test]
fn display_clock_coalesces_rtc_reads_and_invalidates_on_timer_reset() {
    let c=DisplayClock::default();
    let a=WallClock {second:16,..WallClock::default()};
    let b=WallClock {second:17,..a};
    assert_eq!(c.sample(12.,||a),a);
    assert_eq!(c.sample(12.05,||panic!("redundant RTC port reads")),a);
    assert_eq!(c.sample(12.11,||b),b);
    assert_eq!(c.sample(9.,||a),a);
    assert_eq!(c.sample(0.,||b),b);
    assert_eq!(c.sample(0.,||a),a);
    assert_eq!(c.sample(f64::NAN,||b),b);
}

/// Bounded response from the cooperative HTTP transport.
#[derive(Debug, PartialEq, Eq)]
pub enum HttpProgress {
    /// Payload bytes seen so far. A missing length is not zero.
    Receiving {
        /// Number of payload bytes received.
        received: usize,
        /// Declared payload length, when known.
        total: Option<usize>,
    },
    /// Final status and bounded response body.
    Complete {
        /// Validated address of the final response after redirects.
        url: String,
        /// HTTP response status code.
        status: u16,
        /// Media type reported by the peer.
        content_type: String,
        /// Declared Content-Length before decoding, when present.
        wire_length: Option<usize>,
        /// Validated Content-Range, subject to CORS exposure rules.
        content_range: Option<orbita_web::ContentRange>,
        /// Received body without the HTTP headers.
        body: Vec<u8>,
    },
}

/// Snapshot from the active network interface. Optional fields are absent
/// until configured by the driver, DHCP or a router advertisement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EthernetInfo {
    /// Device name from the interface registry.
    pub device: String,
    /// Driver link status.
    pub up: bool,
    /// Link-layer address.
    pub mac: String,
    /// IPv4 address including the prefix length, when assigned.
    pub address: Option<String>,
    /// IPv4 default gateway, when present.
    pub gateway: Option<String>,
    /// IPv4 DNS server.
    pub dns: Option<String>,
    /// Globally configured IPv6 address or the link-local one.
    pub ipv6: Option<String>,
    /// Whether the DHCPv4 lease is bound.
    pub dhcp: bool,
}

/// No user text, titles, paths, account identifiers or addresses cross
/// the developer USB interface. Times are monotonic, in microseconds.
#[derive(Debug, Clone, Copy)]
pub struct DebugSample {
    /// Elapsed milliseconds since the session began.
    pub ms: u64,
    /// Observed frame rate, rounded to whole frames per second.
    pub fps: u16,
    /// UI work during the last measured frame.
    pub ui_us: u32,
    /// Time spent rendering the last measured frame.
    pub render_us: u32,
}

/// Session state reported by the dedicated USB serial driver.
#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
pub enum DebugUsb {
    /// No compatible controller has been bound.
    #[default]
    Missing,
    /// Available but not started.
    Off,
    /// Enumeration or endpoint setup in progress.
    Connecting,
    /// Transmitting. The counter counts completed reports.
    Online(u64),
    /// No device or cable was detected.
    Disconnected,
    /// The host port refused access to this session.
    Denied,
    /// Timeout, incompatible adapter or transfer error.
    Failed,
}

/// Request ceiling of the existing 8 MiB native document protocol. A large classic source
/// is sent separately from the document snapshot.
pub const V8_REQUEST_LIMIT: usize =
    orbita_web::WIDE_CLASSIC_SCRIPT_BYTES + orbita_abi::nr::SCRIPT_REPLY_LIMIT;
/// Exclusive to a memory-admitted document with both classic protocols.
pub const V8_LARGE_REQUEST_LIMIT: usize =
    orbita_web::LARGE_CLASSIC_SCRIPT_BYTES + orbita_abi::nr::SCRIPT_REPLY_LIMIT;
/// Browser messages must fit the same response budget as the Wasm engine.
pub const V8_REPLY_LIMIT: usize = orbita_abi::nr::SCRIPT_REPLY_LIMIT;
// Only an instrumented browser recognizes the optional OBV1 startup flags.
// Bits 11 and 12 of the command count, separate from the request flags.
pub(crate) const V8_LATE_THROW: u8 = if cfg!(feature = "web-request-profile") { 0x08 } else { 0 };
pub(crate) const V8_LATE_KINDS: u8 = if cfg!(feature = "web-request-profile") { 0x10 } else { 0 };
pub(crate) const V8_API_MISSES: u8 = if cfg!(feature = "web-timing") { 2 } else { 0 };
pub(crate) const V8_API_RECEIVER: u8 = if cfg!(feature = "web-timing") { 4 } else { 0 };
pub(crate) const V8_API_CLUES: u8 = if cfg!(feature = "web-timing") { 8 } else { 0 };
pub(crate) const V8_REFERENCE_GLOBALS: u8 = if cfg!(feature = "web-timing") {
    0x10
} else {
    0
};
pub(crate) const V8_STARTUP_TIMING: u8 = if cfg!(feature = "web-timing") {
    0x20
} else {
    0
};
pub(crate) const V8_EXCEPTION_KINDS: u8 = if cfg!(feature = "web-timing") {
    0x40
} else {
    0
};

/// Private, ordered, non-blocking channel for one live document. The guest
/// receives no general file, network, display or other application handles.
/// Never log frames. A handler on a worker must not wait on the UI thread.
/// Dropping the only handle cancels pending work and invalidates the realm.
pub trait V8Port: Send {
    /// This version can suspend for document-scoped ES module imports.
    fn modules(&self) -> bool { false }
    /// Supports local statement breaks and inert frame previews.
    fn inspector(&self) -> bool { false }
    /// Supports step into and step out in replies to a local pause.
    fn stack_stepping(&self) -> bool { false }
    /// This worker can append numeric counters to the initial browser flush.
    /// Older workers retain the original request flags and reply format.
    #[cfg(feature = "web-timing")]
    fn exception_kinds(&self) -> bool { false }
    /// Optional continuation with numeric codes only, without stack inspection.
    #[cfg(feature = "web-timing")]
    fn late_exception_kinds(&self) -> bool { false }
    /// Additional bounded category for the first late Other exception.
    #[cfg(feature = "web-timing")]
    fn late_throw(&self) -> bool { false }
    /// The worker can measure the first flush and omit time spent waiting
    /// on the synchronous browser channel. No timestamps enter the page.
    #[cfg(feature = "web-timing")]
    fn startup_timing(&self) -> bool { false }
    /// The diagnostic worker recognizes a fixed set of browser interfaces.
    /// No message, property name or source text crosses this channel.
    #[cfg(feature = "web-timing")]
    fn reference_globals(&self) -> bool { false }
    /// Optional fixed API codes and script ordinals, without page strings.
    #[cfg(feature = "web-timing")]
    fn api_clues(&self) -> bool { false }
    /// One optional category of receiver syntax after complete API clues.
    #[cfg(feature = "web-timing")]
    fn api_receiver(&self) -> bool { false }
    /// Optional nearby standard interface IDs. Requires receiver diagnostics.
    #[cfg(feature = "web-timing")]
    fn api_misses(&self) -> bool { false }
    /// Optional fixed syntax codes after a failed prototype candidate search.
    #[cfg(feature = "web-timing")]
    fn prototype_site(&self) -> bool { false }
    /// Fixed reasons for a missing computed key after an unresolved site.
    #[cfg(feature = "web-timing")]
    fn prototype_read(&self) -> bool { false }
    /// Numeric reasons why a correlated interface did not pass both absence checks.
    #[cfg(feature = "web-timing")]
    fn prototype_filter(&self) -> bool { false }
    /// A hint cannot select another packet. Recheck the channel and sequence.
    #[cfg(feature = "v8-callbacks")]
    fn pending_short_callback(&self, _sequence: u32) -> bool { false }
    /// Host-measured callback round trips for this private channel.
    #[cfg(feature = "web-v8-wait")]
    fn callback_waits(&self) -> Option<[u64; 8]> { None }
    /// Older workers accepted a 2 MiB source plus 512 KiB for framing.
    fn request_limit(&self) -> usize { 2_621_440 }
    /// Transfer one non-empty frame. There is at most one outstanding request.
    /// Failure is terminal. An accepted script must never be retried.
    fn send(&mut self, frame: Vec<u8>) -> bool;
    /// Return a single bounded response or a permanent transport failure.
    fn receive(&mut self) -> core::task::Poll<Result<Vec<u8>, ()>>;
}

/// A system-registered desktop program. The running identity is obtained
/// from the kernel job, never from a window title or a user-supplied path.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DesktopProgram {
    /// Not registered on this boot medium.
    Missing,
    /// Available for a new launch.
    Ready,
    /// Active instance and its process ID.
    Running(u32),
}

/// Порт системы — всё, что оболочке нужно от ОС.
pub trait SystemPort {
    /// Only a compatible native V8 worker with sufficient free memory can
    /// expand the browser's external classic script allowance. WebViews,
    /// ordinary SDK clients and other engines keep the baseline by default.
    fn wide_classic_scripts(&self) -> bool {
        false
    }
    /// A separate native document grant, valid only with the wide profile.
    /// SDK ports, WebViews and ordinary engines never opt in by default.
    fn large_classic_scripts(&self) -> bool {
        false
    }
    /// Reserve an isolated browser worker for this navigation. A port unable
    /// to enforce process isolation, cancellation, memory and time limits
    /// returns None before any source or document state leaves the browser.
    fn open_v8(&mut self, _epoch: u64, _url: &str, _max_source: usize) -> Option<Box<dyn V8Port>> {
        None
    }
    /// AP-safe monotonic microseconds for instrumented script workers only.
    #[cfg(feature = "web-timing")]
    fn web_script_clock(&self) -> Option<fn() -> u64> { None }
    /// Worker calls and elapsed guest time by fixed phases. No URLs or JS.
    #[cfg(feature = "web-timing")]
    fn web_script_cost(&self, _document: u64, _calls: [u32; 8], _us: [u64; 8]) {}
    /// Validated request counts and intervals for the completed startup batch.
    #[cfg(feature = "web-v8-wait")]
    fn web_callback_waits(&self, _document: u64, _counts: [u64; 10]) {}
    /// Completed initial V8 batch. Counts of tag and byte limit refusals,
    /// missing external bodies, submitted scripts, DOM errors and V8 exceptions.
    #[cfg(feature = "web-timing")]
    fn web_script_errors(&self, _document: u64, _counts: [u32; 6]) {}
    /// Initial V8 failures by step and intrinsic prototype. Contains only
    /// counts of compile, module, reference, type, range, syntax and other.
    #[cfg(feature = "web-timing")]
    fn web_exception_kinds(&self, _document: u64, _counts: [u32; 7]) {}
    /// Bounded set of known names matched in reference exceptions.
    #[cfg(feature = "web-timing")]
    fn web_reference_globals(&self, _document: u64, _mask: u64) {}
    /// The first ReferenceError and TypeError on the initial publication.
    #[cfg(feature = "web-timing")]
    fn web_api_clues(&self, _document: u64, _codes: [u32; 2]) {}
    /// Entry kinds for the two API clues in the same order. Zero means no
    /// clue. Codes 1–4 mean inline classic, external classic, inline module
    /// and external module. No source text or location is included.
    #[cfg(feature = "web-timing")]
    fn web_api_sources(&self, _document: u64, _sources: [u8; 2]) {}
    /// Lexical receiver hint only. No token, location or subscript value.
    #[cfg(feature = "web-timing")]
    fn web_api_receiver(&self, _document: u64, _receiver: u8) {}
    /// Up to four nearby missing interface IDs. Zero is trailing padding.
    #[cfg(feature = "web-timing")]
    fn web_api_misses(&self, _document: u64, _codes: [u16; 4]) {}
    /// Operation, declaration, search outcome and optional standard member.
    #[cfg(feature = "web-timing")]
    fn web_prototype_site(&self, _document: u64, _codes: [u16; 4]) {}
    /// Missing initial script bodies by admission, policy, integrity,
    /// transport, HTTP status, body validation or other reason.
    #[cfg(feature = "web-timing")]
    fn web_missing_scripts(&self, _document: u64, _counts: [u32; 7]) {}
    /// Bind the tab-local document epoch to its globally unique worker group.
    /// Neither value describes a URL, process address or script.
    #[cfg(feature = "web-timing")]
    fn web_v8_group(&self, _document: u64, _group: u64) {}
    /// End of the first script batch in an explicitly instrumented guest.
    /// No page-selected text, URLs or error details enter this channel.
    #[cfg(feature = "web-timing")]
    fn web_scripts(&self, _document: u64, _finished: bool, _errors: u32) {}
    /// First later V8 exception batch. Only validated, fixed-vocabulary
    /// counters, source categories and codes, with no strings from the page.
    #[cfg(feature = "web-request-profile")]
    fn web_late_kinds(&self, _document: u64, _counts: [u32; 18]) {}
    /// First and last completed late replies containing errors, and
    /// aggregate DOM error categories. No messages, URLs or event names.
    #[cfg(feature = "web-timing")]
    fn web_late_dom(&self, _document: u64, _counts: [u32; 20]) {}
    /// Dynamic elements and refusals, prepared sources, then completed
    /// V8 steps, DOM errors and exceptions since initial publication.
    #[cfg(feature = "web-timing")]
    fn web_late_scripts(&self, _document: u64, _counts: [u32; 10]) {}
    /// Asset processing counters. Only in an explicitly instrumented guest.
    #[cfg(feature = "web-timing")]
    fn web_assets(&self, _document: u64, _counts: [u32; 16]) {}
    /// Bounded, text-free page milestones after startup. Includes the DOM,
    /// layout and admission counters without exposing the actual documents.
    #[cfg(feature = "web-timing")]
    fn web_page(&self, _document: u64, _state: &'static str, _counts: [u32; 8]) {}
    /// Counts of video elements, selected sources, local object URLs, MSE
    /// commands and failures, followed by attachment and index availability.
    #[cfg(feature = "web-timing")]
    fn web_media(&self, _document: u64, _counts: [u32; 10]) {}
    /// Fixed aggregates for media feature checks and scripted playback.
    #[cfg(feature = "web-timing")]
    fn web_playback(&self, _document: u64, _counts: [u32; 16]) {}
    /// Request and listener counts. Only the final nine are native admission data.
    #[cfg(feature = "web-request-profile")]
    fn web_request_profile(&self, _document: u64, _counts: [u32; 29]) {}
    /// Fixed denial categories from page probes. No arguments or native outcomes.
    #[cfg(feature = "web-request-profile")]
    fn web_codec_refusals(&self, _document: u64, _reasons: u16) {}
    /// Header categories in the low five bits. Only the host can set POST reasons.
    #[cfg(feature = "web-request-profile")]
    fn web_request_refusals(&self, _document: u64, _reasons: u8) {}
    /// One fixed class and failure reason for the first denied header.
    #[cfg(feature = "web-request-profile")]
    fn web_first_header_refusal(&self, _document: u64, _code: u8) {}
    /// Native outcomes of queued Fetch POSTs. No response data or addresses.
    #[cfg(feature = "web-request-profile")]
    fn web_post_outcomes(&self, _document: u64, _counts: [u32; 5]) {}
    /// Visibility, keyboard control and native decoder state for this document.
    /// The final three counters describe one uninterrupted run on one surface.
    #[cfg(feature = "web-timing")]
    fn web_decoder(&self, _document: u64, _counts: [u32; 13]) {}
    /// A new picture submitted to the compositor, with its timestamp in
    /// media time. This measures submission, not a hardware scan-out fence.
    #[cfg(feature = "web-timing")]
    fn web_video(&self, _scope: u64, _frames: u32, _pts_us: u64, _dropped: u32) {}
    /// Read the disk-owned account record once when the desktop starts.
    fn account_store(&mut self, _: crate::shell::accounts::Authority)
        -> crate::shell::accounts::Storage {
        crate::shell::accounts::Storage::Unavailable
    }
    /// Publish one complete, validated account record. A failed write must
    /// not silently fall back to a volatile login.
    fn account_commit(&mut self, _: crate::shell::accounts::Authority, _bytes: &[u8]) -> bool { false }
    /// Reflect a verified identity in the VFS, shell and process loader.
    fn account_identity(&mut self, _: crate::shell::accounts::Authority,
        _change: crate::shell::accounts::Identity<'_>) -> bool { false }
    /// Is it safe to release this user's handle and process state?
    fn account_switch_allowed(&self) -> bool { true }
    /// Take one validated interactive account action from the shell.
    fn account_request(&mut self) -> Option<String> { None }
    /// Dequeue a graphical shell action after normal script evaluation.
    fn ui_action(&mut self) -> Option<(String, Vec<String>)> { None }
    /// Schedule immutable extension work. The worker never accesses the
    /// volume. The GUI publishes the result after rechecking both files.
    fn module_task(&mut self, task: orbita_modules::Task)
        -> ThumbnailRequest<Result<orbita_modules::Candidate, orbita_modules::Error>>
    {
        cooperative_module(task)
    }
    /// Run a single bounded credential job. Ports with worker support should
    /// queue the immutable task and return a ticket instead of blocking.
    fn account_job(&mut self, task: crate::shell::accounts::Task)
        -> ThumbnailRequest<crate::shell::accounts::Answer> {
        ThumbnailRequest::Ready(task.run())
    }

    /// Fill the entire slice from the platform's secure entropy source.
    /// On failure discard the output. There is no clock-based fallback.
    fn random_bytes(&self, _bytes: &mut [u8]) -> bool { false }

    /// Poll the diagnostic endpoint, or revoke the session with None.
    /// The default port has no USB transport.
    fn debug_usb(&mut self, _sample: Option<DebugSample>) -> DebugUsb { DebugUsb::Missing }

    /// Service queues during rasterization and idle time. Never consume
    /// transient input owed to the next call to `devices`.
    fn service_io(&mut self, _ms: u64) {}

    /// Guest-local VM transfer channel. Absent on machines without the bus.
    fn nearby(&mut self) -> Option<&mut orbita_mobile::nearby::Link> { None }
    /// Save one accepted copy under Downloads without following or replacing aliases.
    fn store_nearby_copy(&mut self, _name: &str, _bytes: &[u8]) -> Result<String, String> {
        Err(String::from("Sharing storage unavailable"))
    }

    /// Advance the nonblocking device controller at a monotonic timestamp.
    /// Missing capabilities are absent even on the portrait desktop.
    fn devices(&mut self, _ms: u64) -> orbita_mobile::Devices { Default::default() }
    /// A snapshot of explicitly attached Bluetooth transports.
    #[cfg(feature = "test-kit")]
    fn bluetooth(&self) -> bluetooth::Summary { Default::default() }
    /// The device inspector can request two local information fields.
    /// Only an explicit click on the active USB generation may call this.
    #[cfg(feature = "test-kit")]
    fn inspect_usb_hci(&mut self, _instance: u64) -> bool { false }
    /// Request one image for a visible camera view. A platform without
    /// a named camera source reports it as unavailable.
    fn camera_frame(&mut self, _owner: u64) -> orbita_mobile::camera::Capture {
        orbita_mobile::camera::Capture::Offline
    }

    /// Observe a built-in terminal attaching to or leaving the desktop.
    /// The id is a window handle, without a process id or command text.
    fn terminal_window(&mut self, _id: u64, _attached: bool) {}

    /// Observe the initial, validated section of a newly attached built-in
    /// Settings window. Only the view's static key and window handle are exposed.
    fn settings_opened(&mut self, _id: u64, _section: &'static str) {}

    /// Enqueue a typed modem action. A false result leaves the current state unchanged.
    fn mobile_action(&mut self, _ms: u64, _action: orbita_mobile::Action) -> bool { false }
    /// Queue an immediate one-shot or cancellation for a confirmed device.
    /// True denotes transport acceptance, never proof of a physical vibration.
    fn vibrate(
        &mut self,
        _ms: u64,
        _device: orbita_mobile::haptics::Device,
        _action: orbita_mobile::haptics::Action,
    ) -> bool { false }
    /// Report the availability of an optional, registered desktop program.
    fn desktop_program(&self, _name: &str) -> DesktopProgram { DesktopProgram::Missing }

    /// Return already verified artwork for a registered launcher entry.
    fn desktop_icon(&self, _name: &str) -> Option<crate::view_updates::WindowIcon> { None }

    /// Launch a registered package directly with at most one literal argument.
    /// Kernel desktops return the new PID or a launch error. Hosts without
    /// a process loader return None to support the in-memory UI emulator.
    /// The reserved ID ties early exit and cancellation to the initiating window.
    fn start_window(&mut self, _name: &str, _arg: Option<&str>, _reserved: u64) -> Option<Result<u32, String>> { None }

    /// Keep only the identity of the file selected explicitly in Files.
    #[cfg(feature = "source-window")]
    fn pick_source_window(&mut self, _path: &str) -> Option<source_window::Selection> { None }

    /// Snapshot a directory row for the Files confirmation menu without granting access.
    #[cfg(feature = "source-window")]
    fn pick_source_folder(&mut self, _path: &str) -> Option<source_window::Folder> { None }

    /// Launch the selected local file. Only a confirmed folder may accompany it.
    /// No command line or network authority enters this call.
    #[cfg(feature = "source-window")]
    fn start_picked_source(
        &mut self, _path: &str, _selection: &source_window::Selection,
        _folder: Option<source_window::Folder>,
    ) -> Result<u32, source_window::Failure> { Err(source_window::Failure::Unavailable) }

    /// Name of the profile to verify on explicit request. Metadata only.
    /// This is a menu hint and cannot grant access or start a reader.
    #[cfg(feature = "source-desktop-disk")]
    fn source_tcp_candidate(&self, _path: &str) -> Option<&'static str> { None }

    /// Confirm one checked file for public outbound TCP, without granting
    /// any folder or adding arguments. The kernel authenticates it again.
    #[cfg(feature = "source-desktop-disk")]
    fn start_picked_source_tcp(
        &mut self, _path: &str, _selection: &source_window::Selection,
    ) -> Result<u32, source_window::Failure> { Err(source_window::Failure::Unavailable) }

    /// Launch the registered Telegram once with outbound public TCP. Only
    /// the dedicated user action may request this. No package argument,
    /// saved preference or already running process inherits the permission.
    fn start_telegram_online(&mut self, _reserved: u64) -> Option<Result<u32, String>> { None }

    /// Сведения о системе.
    fn info(&self) -> SysInfo;
    /// Return a connected or disconnected interface only if the platform reports one.
    fn ethernet(&self) -> Option<EthernetInfo> { None }
    /// Low-cost link indicator. No address formatting on each status update.
    fn wired_link(&self) -> bool { self.ethernet().is_some_and(|i| i.up) }
    /// Redacted default transport for Android apps with ACCESS_NETWORK_STATE.
    /// Never expose addresses, profile identities or network controller access.
    fn android_network(&self) -> Option<orbita_apk::Network> { None }
    /// Secure WebSocket with a native document origin and a list of subprotocols.
    /// Never fall back to a raw TCP stream when no secure adapter exists.
    fn wss_open(&mut self, _url: &str, _document: &str, _client: HttpClient,
                _protocols: &[String]) -> Result<u64, String> {
        Err(String::from("WSS unavailable"))
    }
    /// Send a bounded text, binary or close message to this document's socket.
    fn wss_send(&mut self, _ticket: u64, _message: WebSocketSend<'_>) -> Result<(), String> {
        Err(String::from("WSS unavailable"))
    }
    /// Poll one authenticated event without waiting for a packet.
    fn wss_poll(&mut self, _ticket: u64) -> Result<Option<WebSocketEvent>, String> {
        Err(String::from("WSS unavailable"))
    }
    /// Drop the connection on navigation, permission change or window close.
    fn wss_cancel(&mut self, _ticket: u64) {}
    /// Start a browser request with native device and language preferences.
    /// Ports without metadata support retain the original transport checks.
    fn http_browser(
        &mut self,
        url: &str,
        client: HttpClient,
        request: HttpRequest<'_>,
    ) -> Result<u64, String> {
        match request {
            HttpRequest::Navigate => self.http_start(url),
            HttpRequest::Resource(page) => self.http_resource(url, page),
            HttpRequest::Asset(page, group) => self.http_asset(url, page, group),
            HttpRequest::ClassicScript { document, anonymous, .. }
            | HttpRequest::LargeClassicScript { document, anonymous, .. } => {
                if anonymous {
                    self.http_anonymous(url, document)
                } else {
                    self.http_asset(url, document, client.document)
                }
            }
            // A legacy port cannot issue an OPTIONS preflight. Never fall
            // back to the direct POST interface with a cross-origin body.
            HttpRequest::Fetch { .. } | HttpRequest::AnonymousPost(_, _) => {
                Err(String::from("CORS preflight unavailable"))
            }
            HttpRequest::Post(page, body) => self.http_post(url, page, body),
            HttpRequest::Range(page, range, anonymous) => self.http_range(url, page, range, anonymous),
            HttpRequest::Anonymous(page) => self.http_anonymous(url, page),
        }
    }
    /// Queue one GET without blocking the frame loop.
    fn http_start(&mut self, _url: &str) -> Result<u64, String> {
        Err(String::from("HTTP unavailable"))
    }
    /// Start a user-selected, streaming speed test. No document is retained.
    fn http_measure(&mut self, _url: &str) -> Result<u64, String> {
        Err(String::from("Network measurement unavailable"))
    }
    /// Receive byte and time counters. Cancellation uses `http_cancel`.
    fn http_measure_poll(&mut self, _ticket: u64) -> Result<MeasureProgress, String> {
        Err(String::from("Network measurement unavailable"))
    }
    /// Fetch a document subresource. The port must enforce the origin on
    /// requests and redirects. Ports with only unrestricted GETs refuse it.
    fn http_resource(&mut self, _url: &str, _document: &str) -> Result<u64, String> {
        Err(String::from("HTTP subresources unavailable"))
    }
    /// Request a same-origin page asset. The browser supplies a distinct
    /// nonzero connection group for every document. Without pooling this
    /// is exactly the ordinary, origin-confined resource operation.
    fn http_asset(&mut self, url: &str, document: &str, _group: u64) -> Result<u64, String> {
        self.http_resource(url, document)
    }
    /// Release idle sockets after the owning document has closed.
    fn http_close_assets(&mut self, _group: u64) {}

    /// Anonymous GET of a cross-origin HTTPS resource. Implementations must
    /// check public addressing, TLS, every redirect and final CORS permission.
    /// Never fall back to navigation or an ordinary unrestricted request.
    fn http_anonymous(&mut self, _url: &str, _document: &str) -> Result<u64, String> {
        Err(String::from("Anonymous HTTPS unavailable"))
    }
    /// A single GET interval. Anonymous requests require the same TLS,
    /// public address and CORS checks as http_anonymous.
    fn http_range(&mut self, _url: &str, _document: &str, _range: HttpRange, _anonymous: bool) -> Result<u64, String> {
        Err(String::from("HTTP byte ranges unavailable"))
    }
    /// Submit a body to the exact protocol, host and port of a document.
    /// Never downgrade this operation to an ordinary navigation or command.
    fn http_post(&mut self, _url: &str, _document: &str, _body: HttpPost) -> Result<u64, String> {
        Err(String::from("HTTP POST unavailable"))
    }
    /// Try to run one bounded script quantum on a spare CPU. This must
    /// never run inline or queue behind the compositor. None means that
    /// the caller still owns its state and can use the normal web queue.
    fn script_worker(&mut self, _run: Box<dyn FnOnce() + Send>) -> Option<Box<dyn ThumbnailTicket<()>>> {
        None
    }
    /// Run a private, bounded browser computation. The callback receives
    /// true on an application processor, false when sharing the UI thread.
    /// A busy worker leaves the data in the browser for a later attempt.
    fn web_job(&mut self, run: Box<dyn FnOnce(bool) + Send>) -> ThumbnailRequest<()> {
        run(false);
        ThumbnailRequest::Ready(Some(()))
    }
    /// Free places for subresources. A saturated port returns zero, an
    /// offline port still accepts a call so its actual error can be shown.
    fn http_resource_slots(&self) -> usize {
        orbita_web::HTTP_SLOTS
    }
    /// True once a top-level transfer has final headers indicating a file.
    /// Unknown responses and ordinary navigation remain in the address bar.
    fn http_downloading(&self, _ticket: u64) -> bool {
        false
    }
    /// Advance a request. Completion and failure both consume the ticket.
    fn http_poll(&mut self, _ticket: u64) -> Result<HttpProgress, String> {
        Err(String::from("HTTP unavailable"))
    }
    /// Release a pending request on navigation or window close.
    fn http_cancel(&mut self, _ticket: u64) {}
    /// Выполнить строку shell'а.
    fn exec(&mut self, line: &str) -> ExecOutput;
    /// Execute `line` in the absolute working directory `cwd` of one window.
    ///
    /// On return `cwd` contains the directory after execution (including
    /// `cd`), and the system's default directory is unchanged. Output and
    /// exit status are returned even for a failed command.
    fn exec_at(&mut self, cwd: &mut String, line: &str) -> ExecOutput;
    /// Start only plain, interactive installs. Return None to run the shell
    /// normally (including scripts, compounds and volatile volumes).
    fn begin_install(&mut self, _line: &str) -> Option<Result<String, String>> { None }
    /// Capture a class or JAR by its literal path without constructing a command.
    fn java_snapshot(&mut self, _format: orbita_jvm::Format, _path: &str) -> Result<orbita_jvm::Task, orbita_jvm::Error> {
        Err(orbita_jvm::Error::Storage)
    }
    /// Inspect class metadata and static links without executing bytecode.
    fn java_review(&mut self, task: orbita_jvm::Task)
        -> ThumbnailRequest<Result<orbita_jvm::Info, orbita_jvm::Error>>
    {
        ThumbnailRequest::Ready(Some(task.inspect()))
    }
    /// Snapshot a plain, interactive Java command. Complex lines stay with
    /// the normal shell for expansion, pipelines and redirection.
    fn java_task(&mut self, _cwd: &str, _line: &str) -> Option<Result<orbita_jvm::Task, orbita_jvm::Error>> { None }
    /// Schedule bounded bytecode execution without exposing host capabilities.
    fn java_run(&mut self, task: orbita_jvm::Task)
        -> ThumbnailRequest<Result<orbita_jvm::Output, orbita_jvm::Error>>
    {
        ThumbnailRequest::Ready(Some(task.run_inline()))
    }
    /// Check an immutable image. External ports that only provide
    /// snapshots can execute it but cannot authorize a file change.
    fn compat_review(&mut self, path: &str) -> Result<orbita_compat::Review, orbita_compat::Error> {
        orbita_compat::Review::inspect(self.compat_snapshot(path)?)
    }
    /// Return personal portable-program basenames. No program executes.
    fn compat_catalog(&mut self) -> Result<Vec<String>, orbita_compat::Error> {
        Ok(Vec::new())
    }
    /// The foreground owner must confirm the exact installation or removal.
    fn compat_apply(&mut self, _change: &orbita_compat::Portable) -> Result<(), orbita_compat::Error> {
        Err(orbita_compat::Error::Storage)
    }
    /// Capture a local ORBIMG or EXE for interactive review. No code runs.
    fn compat_snapshot(&mut self, _path: &str) -> Result<orbita_compat::Task, orbita_compat::Error> {
        Err(orbita_compat::Error::Storage)
    }
    /// Recognize a standalone, explicitly requested console invocation.
    fn compat_task(&mut self, _cwd: &str, _line: &str) -> Option<Result<orbita_compat::Invocation, orbita_compat::Error>> { None }
    /// Persist a transcript to an explicitly selected, revalidated target.
    fn compat_save(&mut self, _target: orbita_compat::Destination, _text: &str) -> Result<(), orbita_compat::Error> {
        Err(orbita_compat::Error::Storage)
    }
    /// Observe the transition from a confirmed Win64 snapshot to Running.
    #[cfg(feature = "test-win-input")]
    fn win_input_approved(&mut self, _window: u64, _sequence: u64) {}
    /// Bind the next call to this visible invocation in the same window.
    #[cfg(feature = "test-win-input")]
    fn win_input_poll(&mut self, _window: u64, _sequence: u64) {}
    /// The output panel has emitted its drawing commands for this layout.
    #[cfg(feature = "test-win-input")]
    fn win_input_drawn(&mut self, _window: u64, _sequence: u64) {}
    /// Schedule one confirmed text-only program in private virtual memory.
    fn compat_run(&mut self, task: orbita_compat::Task)
        -> ThumbnailRequest<Result<orbita_compat::Output, orbita_compat::Error>>
    {
        ThumbnailRequest::Ready(Some(task.run_inline()))
    }
    /// Commit the terminal exit status after a foreground program ends.
    fn program_status(&mut self, _status: u32) {}
    /// Main-thread Handler deadlines use Android uptime, in milliseconds.
    /// This must use the same origin as the native SystemClock service.
    fn android_uptime_ms(&self) -> Option<u64> { None }
    /// Read the APK filenames in this user's private application directory.
    fn android_catalog(&mut self) -> Result<Vec<String>, orbita_apk::Error> {
        Err(orbita_apk::Error::Storage)
    }
    /// Menu label and optional raster icon. Only installed IDs in this
    /// profile are eligible. This never opens the application.
    fn android_shortcut(&mut self, _id: &str, _tag: &str) -> Result<orbita_apk::Shortcut, orbita_apk::Error> {
        Err(orbita_apk::Error::Storage)
    }
    /// Review one immutable snapshot without installation or executable permissions.
    fn android_preview(&mut self, _path: &str) -> Result<orbita_apk::Preview, orbita_apk::Error> {
        Err(orbita_apk::Error::Limit)
    }
    /// Candidate source paths for the active profile. Never launches or grants access.
    #[cfg(feature = "stream-launch")]
    fn android_stream_catalog(&mut self) -> Result<Vec<String>, orbita_apk::Error> {
        Ok(Vec::new())
    }
    /// Bind a completed v2 review to the same file, owner and login without entering code.
    #[cfg(feature = "stream-launch")]
    fn android_stream_review(
        &mut self, _path: &str, _preview: &mut orbita_apk::Preview,
    ) -> Result<Option<orbita_apk::storage::StreamReview>, orbita_apk::Error> {
        Ok(None)
    }
    /// Try a spare CPU for a large APK. Busy retries on the next frame.
    /// Ready(None) keeps the source on the cooperative check path.
    #[cfg(feature = "stream-launch")]
    fn android_stream_scan(&mut self, _card: &mut orbita_apk::Preview)
        -> Result<ThumbnailRequest<orbita_apk::PreviewScan>, orbita_apk::Error>
    {
        Ok(ThumbnailRequest::Ready(None))
    }
    /// Verify only DEX from one confirmed source. Dropping a pending
    /// ticket must never edit storage or enter a native process. During
    /// the confirmation frame only a nonblocking offer is allowed. Busy
    /// leaves the review untouched for the next frame.
    #[cfg(feature = "stream-launch")]
    fn android_stream_verify(
        &mut self, review: &mut Option<Box<orbita_apk::storage::StreamReview>>,
        allow_inline: bool,
    )
        -> ThumbnailRequest<Result<Box<orbita_apk::storage::StreamReview>, orbita_apk::Error>>
    {
        if !allow_inline {
            return ThumbnailRequest::Busy;
        }
        ThumbnailRequest::Ready(review.take().map(|mut r| r.verify_dex().map(|()| r)))
    }
    /// Apply one explicit touch on that exact card. Installation and opening are separate.
    #[cfg(feature = "stream-launch")]
    fn android_stream_apply(
        &mut self, _review: &mut orbita_apk::storage::StreamReview,
        _action: orbita_apk::storage::StreamAction, _started_ms: Option<u64>,
        _zone: orbita_apk::TimeZone,
    ) -> Result<Option<orbita_apk::storage::StreamStop>, orbita_apk::Error> {
        Err(orbita_apk::Error::Storage)
    }
    /// Capture a bounded, immutable source after checking every path component.
    fn android_snapshot(&mut self, _path: &str) -> Result<alloc::sync::Arc<Vec<u8>>, orbita_apk::Error> {
        Err(orbita_apk::Error::Storage)
    }
    /// Parse one immutable APK without launching it or accessing the system.
    fn android_review(&mut self, source: alloc::sync::Arc<Vec<u8>>)
        -> ThumbnailRequest<Result<orbita_apk::Package, orbita_apk::Error>>
    {
        ThumbnailRequest::Ready(Some(orbita_apk::Package::inspect_snapshot(source)))
    }
    /// Apply one reviewed operation in the current user's private home.
    fn android_apply(&mut self, _op: orbita_apk::Operation, _package: &orbita_apk::Package)
        -> Result<(), orbita_apk::Error> { Err(orbita_apk::Error::Storage) }

    /// Load a preference snapshot for an explicitly approved installation.
    fn android_preferences(&mut self, _package: &orbita_apk::Package)
        -> Result<orbita_apk::Preferences, orbita_apk::Error> { Err(orbita_apk::Error::Storage) }
    /// Commit only an already completed event in the same login session.
    fn android_save(&mut self, _activity: &mut orbita_apk::Activity)
        -> Result<(), orbita_apk::Error> { Err(orbita_apk::Error::Storage) }

    /// Inspect a local package and return its canonical app ID and declared version.
    /// No program is executed. The host must validate again on installation.
    fn inspect_package(&self, _bytes: &[u8]) -> Result<(String, String), String> {
        Err(String::from("ORBEXEC unavailable"))
    }
    /// Transfer the same reviewed snapshot into the cooperative installation queue.
    fn install_file(&mut self, _bytes: Vec<u8>) -> Result<String, String> {
        Err(String::from("Persistent installation unavailable"))
    }
    /// Explicitly installed apps, distinct from bundled packages.
    fn installed_apps(&mut self) -> Option<Vec<String>> { None }
    /// Advance one bounded slice. Values below 100 indicate work remaining.
    fn poll_install(&mut self, _cancel: bool) -> Result<u8, String> {
        Err(String::from("install unavailable"))
    }

    /// Run a command attached to the current graphical session. Backends
    /// without preference services still execute ordinary shell commands.
    fn exec_session(&mut self, cwd: &mut String, line: &str, _settings: &mut crate::shell::Settings) -> ExecOutput {
        self.exec_at(cwd, line)
    }
    /// Noninteractive ports cannot answer a suspended condition.
    #[cfg(feature = "system")]
    fn exec_terminal(&mut self, cwd: &mut String, settings: &mut crate::shell::Settings,
        input: orbita_shell::TerminalInput<'_>) -> TerminalOutput
    {
        use orbita_shell::TerminalInput;
        match input {
            TerminalInput::Line(line) => (self.exec_session(cwd, line, settings), None),
            TerminalInput::Reply(..) => (ExecOutput { status: 125, ..Default::default() }, None),
        }
    }

    /// The terminal has consumed this line's output and final shell status.
    #[cfg(feature = "terminal-result")]
    fn terminal_result(&mut self, _status: u32) {}

    /// Текущий каталог shell'а (для приглашения).
    fn cwd(&self) -> String;
    /// Monotonic RAM invalidation token. No file reads occur when unchanged.
    fn fs_revision(&self) -> Option<u64> { None }
    /// Stable RAM inode and content generation for a previously listed file.
    fn file_stamp(&self, _path:&str) -> Option<(u64,u64)> { None }
    /// A port implementing bounded reads checks this identity before
    /// every copy. Simpler ports keep the legacy whole-file fallback.
    fn file_snapshot(&self, _path: &str) -> Option<FileSnapshot> { None }
    /// Identity for a user-approved transfer. Reject links at every component,
    /// hard links and non-canonical paths. Never fall back to raw file reads.
    fn share_snapshot(&self, _path: &str) -> Option<FileSnapshot> { None }
    /// Pin exactly one explicitly approved version. Ports without a
    /// verified personal filesystem must not fall back to reading a path.
    fn pin_shared_file(&mut self, _path: &str, _snapshot: FileSnapshot)
        -> Option<alloc::sync::Arc<Vec<u8>>> { None }
    /// Append at most maximum bytes from the original file at dest.len().
    /// A replaced file must return false without appending any data.
    fn copy_file_chunk(&self, _path: &str, _snapshot: FileSnapshot,
        _dest: &mut Vec<u8>, _maximum: usize) -> bool { false }
    /// Prepare a card for a visible file. Small or single-threaded ports
    /// decode at most one card per idle tick.
    fn thumbnail(&mut self, path:&str) -> ThumbnailRequest {
        let bytes = self.read_limited(path, crate::gfx::bitmap::photos::MAX_FILE);
        ThumbnailRequest::Ready(bytes.as_deref().and_then(|b|decode_file_thumbnail(path,b)))
    }
    /// Load, rotate or encode an image outside the rendering loop when
    /// worker cores are available. On small ports the operation is immediate.
    fn photo(&mut self, task: crate::gfx::bitmap::photos::Task)
        -> ThumbnailRequest<crate::gfx::bitmap::photos::Output>
    {
        ThumbnailRequest::Ready(task.snapshot(self).and_then(|work| work.run()))
    }
    /// Submit an already copied file. Busy leaves it available for retry.
    fn photo_work(&mut self, job: &mut Option<crate::gfx::bitmap::photos::Work>)
        -> ThumbnailRequest<crate::gfx::bitmap::photos::Output>
    {
        ThumbnailRequest::Ready(job.take().and_then(|work| work.run()))
    }
    /// Advance one video work item. A busy scheduler can leave the input
    /// intact for retry. On a single CPU, decode just one bounded slice.
    fn video(&mut self, job: &mut Option<crate::apps::video::DecodeJob>)
        -> ThumbnailRequest<crate::apps::video::DecodeReply>
    {
        ThumbnailRequest::Ready(job.take().map(|work| work.run()))
    }
    /// Содержимое каталога.
    fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, String>;
    /// Прочитать файл целиком.
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String>;
    /// Read regular-file metadata and bytes for a read-modify-write operation.
    /// Volume ports require an absolute path without aliases.
    /// Only a positively missing file is represented by `Ok(None)`. Ports that
    /// cannot distinguish absence and failure conservatively return an error.
    fn read_optional(&mut self, path: &str, limit: usize) -> Result<Option<Vec<u8>>, String> {
        self.read_limited(path,limit).map(Some).ok_or_else(|| String::from("Cannot read file"))
    }
    /// Read a small resource by exact path, including private dotfiles.
    /// Volume ports check metadata before copying the bytes.
    fn read_limited(&mut self, path: &str, limit: usize) -> Option<Vec<u8>> {
        self.read_file(path).ok().filter(|raw| raw.len() <= limit)
    }
    /// Записать файл целиком (создаёт при необходимости).
    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<(), String>;
    /// Publish complete bytes under a new literal path in one operation.
    /// A port without exclusive create support must never fall back to replacing.
    fn write_new(&mut self, _path: &str, _data: Vec<u8>) -> Result<(), String> {
        Err(String::from("Exclusive save unavailable"))
    }
    /// Удалить файл или пустой каталог.
    fn remove(&mut self, path: &str) -> Result<(), String>;
    /// Move an existing entry, rejecting an existing destination.
    fn rename(&mut self, _old: &str, _new: &str) -> Result<(), String> {
        Err(String::from("rename unavailable"))
    }
    /// Создать каталог (с родителями).
    fn mkdir(&mut self, path: &str) -> Result<(), String>;
    /// Занято / всего байт на томе.
    fn disk_usage(&mut self) -> (u64, u64);
    /// Локальное время (если платформа знает).
    fn clock(&self) -> Option<WallClock>;
    /// Строка состояния сети («e1000 · 10.0.2.15», «нет сети»).
    fn network(&self) -> String;
    /// The native VPN service is absent on hosts without network control.
    fn vpn(&mut self, _: vpn::Access) -> Option<&mut dyn vpn::Service> { None }
    /// Administrative state of the active Ethernet interface, if available.
    /// Reading the snapshot does not send a packet or wait for link training.
    fn ethernet_up(&self) -> Option<bool> { None }
}

/// Объединяет путь каталога и имя.
///
/// ```
/// use orbita_ui::system::join_path;
/// assert_eq!(join_path("/", "etc"), "/etc");
/// assert_eq!(join_path("/home/user", "a.txt"), "/home/user/a.txt");
/// ```
pub fn join_path(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        let mut s = String::from(dir);
        s.push_str(name);
        s
    } else {
        let mut s = String::from(dir);
        s.push('/');
        s.push_str(name);
        s
    }
}

/// Родительский каталог.
///
/// ```
/// use orbita_ui::system::parent_path;
/// assert_eq!(parent_path("/home/user"), "/home");
/// assert_eq!(parent_path("/home"), "/");
/// assert_eq!(parent_path("/"), "/");
/// ```
pub fn parent_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None => String::from("/"),
        Some(i) => String::from(&trimmed[..i]),
    }
}

/// Форматирует размер: «12 Б», «4.2 КБ», «1.5 МБ», «8 ГБ».
///
/// ```
/// use orbita_ui::system::format_size;
/// assert_eq!(format_size(512), "512 Б");
/// assert_eq!(format_size(4300), "4.2 КБ");
/// ```
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["КБ", "МБ", "ГБ", "ТБ"];
    if bytes < 1024 {
        return alloc::format!("{bytes} Б");
    }
    let mut v = bytes as f64 / 1024.0;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if v >= 10.0 {
        alloc::format!("{} {}", (v + 0.5) as u64, UNITS[u])
    } else {
        let tenths = (v * 10.0 + 0.5) as u64;
        alloc::format!("{}.{} {}", tenths / 10, tenths % 10, UNITS[u])
    }
}

// ------------------------------------------------------------------ ShellPort

#[cfg(feature = "system")]
pub use shell_port::{ShellPort, seed_demo_volume};

#[cfg(feature = "system")]
mod shell_port {
    use super::*;
    use alloc::string::ToString;
    use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId, VolumeInspector};
    use orbita_shell::{NoopShellHost, ShellEnvironment, ShellHost, ShellOutput, ShellRuntime, ShellSystemInfo};

    /// [`SystemPort`] поверх настоящего shell'а Orbita OS и тома в памяти.
    pub struct ShellPort {
        /// Том файловой системы.
        pub fs: MemoryVolume,
        /// Окружение shell'а (cwd, переменные, история).
        pub env: ShellEnvironment,
        runtime: ShellRuntime,
        host: Box<dyn ShellHost>,
        info: SysInfo,
        clock: Option<fn() -> Option<WallClock>>,
        devices: orbita_mobile::Devices,
        camera: Option<Vec<u8>>,
        nearby: Option<orbita_mobile::nearby::Link>,
        network: String,
    }

    struct Collect {
        lines: Vec<String>,
        clear: bool,
    }

    impl ShellOutput for Collect {
        fn write_line(&mut self, line: &str) {
            for l in line.split('\n') {
                self.lines.push(l.to_string());
            }
        }
        fn set_status(&mut self, _status: &str) {}
        fn clear(&mut self) {
            self.lines.clear();
            self.clear = true;
        }
    }

    impl ShellPort {
        /// Создаёт порт.
        ///
        /// Принимает: том, хост сервисов ядра (`run`, `ps`, `ping`), сведения о
        /// системе и функцию часов.
        pub fn new(fs: MemoryVolume, host: Box<dyn ShellHost>, info: SysInfo, clock: Option<fn() -> Option<WallClock>>) -> ShellPort {
            let env = ShellEnvironment::new(ShellSystemInfo::new(
                info.os.clone(),
                info.gpu.clone(),
                info.memory.clone(),
                String::from("auto"),
                info.cpus,
            ));
            ShellPort { fs, env, runtime: ShellRuntime::new(), host, info, clock, devices: Default::default(), camera: None, nearby: None, network: String::from("нет сети") }
        }

        /// Порт для эмулятора и тестов: засеянный том, хост без ядра.
        ///
        /// ```
        /// use orbita_ui::system::{ShellPort, SystemPort};
        /// let mut port = ShellPort::demo("Эмулятор", "тестовый GPU");
        /// let out = port.exec("echo привет");
        /// assert_eq!(out.lines, vec!["привет".to_string()]);
        /// assert!(port.list_dir("/home/user").unwrap().len() > 2);
        /// ```
        pub fn demo(machine: &str, gpu: &str) -> ShellPort {
            let mut fs = MemoryVolume::new(
                VolumeId(0x0B17_AE57),
                BlockSize(4096),
                131_072,
                FsCapabilities { block_size: BlockSize(4096), features: &[] },
            );
            seed_demo_volume(&mut fs).expect("the demo volume must contain all bundled resources");
            let info = SysInfo {
                os: String::from("Orbita OS 0.1.0"),
                machine: String::from(machine),
                cpus: 1,
                memory: String::from("—"),
                gpu: String::from(gpu),
                renderer: String::from(if gpu=="Software" {"CPU"} else {"GPU"}),
                hostname: String::from("orbita"),
            };
            let mut port = ShellPort::new(fs, Box::new(NoopShellHost), info, None);
            port.env.set_cwd("/home/user");
            port
        }

        /// Attach a device snapshot for the host preview or a scripted test.
        /// Real devices are supplied by the kernel port.
        pub fn set_devices(&mut self, devices: orbita_mobile::Devices) {
            self.devices = devices;
        }

        /// Attach an explicit test transport. No automatic peer is supplied.
        pub fn attach_nearby(&mut self) -> &mut orbita_mobile::nearby::Link {
            let link = self.nearby.get_or_insert_with(Default::default);
            link.transport_changed(true);
            link
        }

        /// Supply a still JPEG as an explicit virtual input in a preview
        /// or test. Passing None simulates unplugging the source.
        pub fn set_camera_input(&mut self, jpeg: Option<Vec<u8>>) -> bool {
            if jpeg.as_ref().is_some_and(|b| b.len() > orbita_mobile::camera::FRAME_LIMIT) {
                return false;
            }
            self.camera = jpeg;
            true
        }

        /// Обновляет сведения о системе (например, GPU после старта рендерера).
        pub fn set_info(&mut self, info: SysInfo) {
            self.info = info;
        }

        /// Задаёт строку состояния сети.
        pub fn set_network(&mut self, s: &str) {
            self.network = String::from(s);
        }

        /// Задаёт функцию часов.
        pub fn set_clock(&mut self, f: fn() -> Option<WallClock>) {
            self.clock = Some(f);
        }
    }

    impl SystemPort for ShellPort {
        fn java_snapshot(&mut self, format: orbita_jvm::Format, path: &str) -> Result<orbita_jvm::Task, orbita_jvm::Error> {
            orbita_jvm::storage::snapshot(&self.fs, format, path, &[])
        }
        fn java_task(&mut self, cwd: &str, line: &str) -> Option<Result<orbita_jvm::Task, orbita_jvm::Error>> {
            orbita_shell::interactive_java(&self.fs, cwd, line)
        }
        fn compat_review(&mut self, path: &str) -> Result<orbita_compat::Review, orbita_compat::Error> {
            orbita_compat::storage::review(&self.fs, path)
        }
        fn compat_catalog(&mut self) -> Result<Vec<String>, orbita_compat::Error> {
            orbita_compat::storage::catalog(&self.fs)
        }
        fn compat_apply(&mut self, change: &orbita_compat::Portable) -> Result<(), orbita_compat::Error> {
            orbita_compat::storage::apply(&mut self.fs, change)
        }
        fn compat_snapshot(&mut self, path: &str) -> Result<orbita_compat::Task, orbita_compat::Error> {
            orbita_compat::storage::snapshot(&self.fs, path, &[])
        }
        fn compat_task(&mut self, cwd: &str, line: &str) -> Option<Result<orbita_compat::Invocation, orbita_compat::Error>> {
            orbita_shell::interactive_compat_job(&self.fs, cwd, line)
        }
        fn compat_save(&mut self, target: orbita_compat::Destination, text: &str) -> Result<(), orbita_compat::Error> {
            target.commit(&mut self.fs, text)
        }
        fn program_status(&mut self, status: u32) { self.env.set_last_status(status); }

        fn android_catalog(&mut self) -> Result<Vec<String>, orbita_apk::Error> {
            orbita_apk::storage::catalog(&self.fs)
        }
        fn android_shortcut(&mut self, id: &str, tag: &str) -> Result<orbita_apk::Shortcut, orbita_apk::Error> {
            orbita_apk::storage::shortcut(&self.fs, id, tag)
        }
        fn android_preview(&mut self, path: &str) -> Result<orbita_apk::Preview, orbita_apk::Error> {
            orbita_apk::storage::preview(&self.fs, path)
        }
        #[cfg(feature = "stream-launch")]
        fn android_stream_catalog(&mut self) -> Result<Vec<String>, orbita_apk::Error> {
            orbita_apk::storage::stream_catalog(&mut self.fs)
        }
        #[cfg(feature = "stream-launch")]
        fn android_stream_review(
            &mut self, path: &str, preview: &mut orbita_apk::Preview,
        ) -> Result<Option<orbita_apk::storage::StreamReview>, orbita_apk::Error> {
            orbita_apk::storage::stream_review(&mut self.fs, path, preview)
        }
        #[cfg(feature = "stream-launch")]
        fn android_stream_apply(
            &mut self, review: &mut orbita_apk::storage::StreamReview,
            action: orbita_apk::storage::StreamAction, _started_ms: Option<u64>,
            zone: orbita_apk::TimeZone,
        ) -> Result<Option<orbita_apk::storage::StreamStop>, orbita_apk::Error> {
            review.apply_with_zone(&mut self.fs, action, zone)
        }
        fn android_snapshot(&mut self, path: &str) -> Result<alloc::sync::Arc<Vec<u8>>, orbita_apk::Error> {
            orbita_apk::storage::snapshot(&self.fs, path)
        }
        fn android_apply(&mut self, op: orbita_apk::Operation, package: &orbita_apk::Package)
            -> Result<(), orbita_apk::Error> {
            orbita_apk::storage::apply(&mut self.fs, op, package)
        }
        fn android_preferences(&mut self, package: &orbita_apk::Package)
            -> Result<orbita_apk::Preferences, orbita_apk::Error> {
            orbita_apk::storage::preferences(&self.fs, package)
        }
        fn android_save(&mut self, activity: &mut orbita_apk::Activity)
            -> Result<(), orbita_apk::Error> {
            orbita_apk::storage::save_preferences(&mut self.fs, activity)
        }

        fn account_store(&mut self, _: crate::shell::accounts::Authority) -> crate::shell::accounts::Storage {
            self.env.enable_account_controls();
            crate::shell::accounts::Storage::Unavailable
        }
        fn account_request(&mut self) -> Option<String> { self.env.take_account_request() }
        fn ui_action(&mut self) -> Option<(String, Vec<String>)> { self.env.take_ui_action() }

        fn nearby(&mut self) -> Option<&mut orbita_mobile::nearby::Link> { self.nearby.as_mut() }
        fn store_nearby_copy(&mut self, name: &str, bytes: &[u8]) -> Result<String, String> {
            super::nearby::store_copy(&mut self.fs, name, bytes)
        }
        fn devices(&mut self, _ms: u64) -> orbita_mobile::Devices { self.devices }
        fn camera_frame(&mut self, _owner: u64) -> orbita_mobile::camera::Capture {
            use orbita_mobile::camera::Capture;
            self.camera.clone().map_or(Capture::Offline, Capture::Jpeg)
        }
        fn info(&self) -> SysInfo {
            self.info.clone()
        }

        fn exec(&mut self, line: &str) -> ExecOutput {
            let mut out = Collect { lines: Vec::new(), clear: false };
            self.runtime.execute_line(&mut self.env, &mut self.fs, &mut out, self.host.as_mut(), line);
            ExecOutput { lines: out.lines, clear: out.clear, status: self.env.last_status() }
        }

        fn exec_at(&mut self, cwd: &mut String, line: &str) -> ExecOutput {
            self.env.swap_cwd(cwd);
            let output = self.exec(line);
            self.env.swap_cwd(cwd);
            output
        }

        fn exec_terminal(&mut self, cwd: &mut String, _settings: &mut crate::shell::Settings,
            input: orbita_shell::TerminalInput<'_>) -> super::TerminalOutput
        {
            self.env.swap_cwd(cwd);
            let mut out = Collect { lines: Vec::new(), clear: false };
            let pending = self.runtime.execute_terminal(
                &mut self.env, &mut self.fs, &mut out, self.host.as_mut(), input,
            );
            self.env.swap_cwd(cwd);
            (ExecOutput { lines: out.lines, clear: out.clear, status: self.env.last_status() }, pending)
        }

        fn cwd(&self) -> String {
            String::from(self.env.cwd())
        }

        fn fs_revision(&self) -> Option<u64> { Some(self.fs.revision()) }
        fn file_stamp(&self,path:&str) -> Option<(u64,u64)> {
            let meta=self.fs.stat_path_nofollow(path).ok()?;
            Some((meta.inode.0,meta.generation))
        }
        fn file_snapshot(&self, path: &str) -> Option<FileSnapshot> {
            FileSnapshot::select(&self.fs, path)
        }
        fn share_snapshot(&self, path: &str) -> Option<FileSnapshot> {
            FileSnapshot::share(&self.fs, path)
        }
        fn pin_shared_file(&mut self, path: &str, snapshot: FileSnapshot)
            -> Option<alloc::sync::Arc<Vec<u8>>>
        {
            let uid = self.env.login_uid().unwrap_or(1000);
            snapshot.pin_shared(&mut self.fs, uid, path)
        }
        fn copy_file_chunk(&self, path: &str, snapshot: FileSnapshot,
            dest: &mut Vec<u8>, maximum: usize) -> bool {
            snapshot.append(&self.fs, path, dest, maximum)
        }
        fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, String> {
            let listing = self.fs.list_path(path).map_err(|e| alloc::format!("{e:?}"))?;
            let mut v: Vec<DirEntry> = listing
                .entries
                .into_iter()
                .filter(|e| !e.name.starts_with('.'))
                .map(|e| DirEntry {
                    is_dir: e.metadata.is_directory(),
                    size: e.metadata.size_bytes,
                    name: e.name,
                })
                .collect();
            v.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
            Ok(v)
        }

        fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
            self.fs.read_file_path(path).map_err(|e| alloc::format!("{e:?}"))
        }

        fn read_optional(&mut self, path: &str, limit: usize) -> Result<Option<Vec<u8>>, String> {
            match self.fs.metadata_literal_file(path) {
                Err(orbita_fs::FsError::NotFound) => Ok(None),
                Ok(meta) if meta.is_file() && meta.size_bytes <= limit as u64 => self.read_file(path).map(Some),
                _ => Err(String::from("Cannot safely update file")),
            }
        }

        fn read_limited(&mut self, path: &str, limit: usize) -> Option<Vec<u8>> {
            let meta = self.fs.stat_path(path).ok()?;
            if meta.is_directory() || meta.size_bytes > limit as u64 { return None; }
            self.read_file(path).ok()
        }

        fn write_file(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
            self.fs.replace_file_path(path, data).map_err(|e| alloc::format!("{e:?}"))
        }

        fn write_new(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
            self.fs.create_file_owned_exclusive(path, data).map_err(|e| alloc::format!("{e:?}"))
        }

        fn remove(&mut self, path: &str) -> Result<(), String> {
            self.fs.remove_path(path).map_err(|e| alloc::format!("{e:?}"))
        }

        fn rename(&mut self, old: &str, new: &str) -> Result<(), String> {
            self.fs.rename_path(old, new).map_err(|e| alloc::format!("{e:?}"))
        }

        fn mkdir(&mut self, path: &str) -> Result<(), String> {
            self.fs.create_dir_all(path).map_err(|e| alloc::format!("{e:?}"))
        }

        fn disk_usage(&mut self) -> (u64, u64) {
            let s = self.fs.space_stats();
            let total = s.total_bytes();
            (total.saturating_sub(s.available_bytes()), total)
        }

        fn clock(&self) -> Option<WallClock> {
            self.clock.and_then(|f| f())
        }

        fn network(&self) -> String {
            self.network.clone()
        }
    }

    /// Засевает том демонстрационной домашней папкой (эмулятор, тесты).
    pub fn seed_demo_volume(fs: &mut MemoryVolume) -> Result<(), orbita_fs::FsError> {
        for d in [
            "/etc",
            "/home/user/Проекты/orbita",
            "/home/user/Документы",
            "/home/user/Загрузки",
            "/home/user/Изображения",
            "/system/apps",
            "/tmp",
            "/var/log",
        ] {
            fs.create_dir_all(d)?;
        }
        for (path, content) in crate::shell::SHELL_RESOURCES.into_iter().chain(crate::shell::APP_RESOURCES.iter().copied()) {
            if let Some((dir,_)) = path.rsplit_once('/') { fs.create_dir_all(dir)?; }
            fs.create_file_path(path, content.as_bytes())?;
        }
        fs.create_file_path("/etc/motd", "Добро пожаловать в Orbita OS.\n".as_bytes())?;
        fs.create_file_path("/etc/hostname", b"orbita\n")?;
        fs.create_file_path(
            "/home/user/readme.md",
            "# Orbita OS\n\nДизайн-система: стекло, шум, ambient-градиенты.\nТерминал понимает пайпы, перенаправления и скрипты.\n".as_bytes(),
        )?;
        fs.create_file_path(
            "/home/user/Документы/план.txt",
            "1. Этап C — virtio-gpu\n2. Этап F — UI-платформа\n3. Тесты в QEMU\n".as_bytes(),
        )?;
        fs.create_file_path("/home/user/Документы/заметки.txt", "Купить кофе.\nПочинить DHCP.\n".as_bytes())?;
        fs.create_file_path(
            "/home/user/Проекты/orbita/main.rs",
            b"fn main() {\n    println!(\"hello, orbita\");\n}\n",
        )?;
        fs.create_file_path("/home/user/Проекты/orbita/Cargo.toml", b"[package]\nname = \"orbita\"\n")?;
        fs.create_file_path("/home/user/Изображения/wallpaper.png", include_bytes!("../../../assets/wallpapers/rainforest.png"))?;
        fs.create_file_path("/home/user/Загрузки/backup.zip", &[0u8; 8192])?;
        fs.create_file_path(
            "/home/user/hello.sh",
            b"echo \"Orbita shell\"\nfor i in 1 2 3; do echo \"step $i\"; done\n",
        )?;
        Ok(())
    }
}

/// Демонстрационная система (для документации и тестов без `feature = "system"`).
pub struct DemoSystem;

impl DemoSystem {
    /// Порт в коробке: с feature `system` — настоящий shell, иначе заглушка.
    pub fn boxed() -> Box<dyn SystemPort> {
        #[cfg(feature = "system")]
        {
            Box::new(ShellPort::demo("Демо", "—"))
        }
        #[cfg(not(feature = "system"))]
        {
            Box::new(NullSystem)
        }
    }
}

/// Пустая система: ничего не умеет, но и не падает.
pub struct NullSystem;

impl SystemPort for NullSystem {
    fn info(&self) -> SysInfo {
        SysInfo { os: String::from("Orbita OS"), ..Default::default() }
    }
    fn exec(&mut self, line: &str) -> ExecOutput {
        ExecOutput { lines: alloc::vec![alloc::format!("{line}: shell недоступен")], clear: false, status: 127 }
    }
    fn exec_at(&mut self, _cwd: &mut String, line: &str) -> ExecOutput {
        self.exec(line)
    }
    fn cwd(&self) -> String {
        String::from("/")
    }
    fn list_dir(&mut self, _path: &str) -> Result<Vec<DirEntry>, String> {
        Ok(Vec::new())
    }
    fn read_file(&mut self, _path: &str) -> Result<Vec<u8>, String> {
        Err(String::from("нет файловой системы"))
    }
    fn write_file(&mut self, _path: &str, _data: &[u8]) -> Result<(), String> {
        Err(String::from("нет файловой системы"))
    }
    fn remove(&mut self, _path: &str) -> Result<(), String> {
        Err(String::from("нет файловой системы"))
    }
    fn mkdir(&mut self, _path: &str) -> Result<(), String> {
        Err(String::from("нет файловой системы"))
    }
    fn disk_usage(&mut self) -> (u64, u64) {
        (0, 0)
    }
    fn clock(&self) -> Option<WallClock> {
        None
    }
    fn network(&self) -> String {
        String::from("нет сети")
    }
}

#[cfg(all(feature="system",test))]
#[test]
fn shell_and_settings_templates_do_not_interrupt_demo_home_setup() {
    let mut sys=DemoSystem::boxed();
    for (path, content) in crate::shell::SHELL_RESOURCES.into_iter().chain(crate::shell::APP_RESOURCES.iter().copied()) {
        assert_eq!(sys.read_file(path).unwrap(),content.as_bytes());
    }
    assert!(sys.read_file("/home/user/readme.md").unwrap().starts_with(b"# Orbita"));
}
