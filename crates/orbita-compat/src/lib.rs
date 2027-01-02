//! Reviewed console and window APIs. The kernel installs checked import
//! plans in ring 3. The hosted reference interpreter is excluded from all
//! Orbita firmware targets.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;

#[cfg(not(any(target_os = "uefi", target_os = "none")))]
mod cpu;
mod dialog;
pub use dialog::{DialogAnswer, DialogIcon, DialogPrimary, Message};
mod image;
mod memory;
pub mod native;
mod platform;
mod shortcut;
#[cfg(feature = "storage")]
pub mod storage;

/// A program inspected by the trusted UI before the user chooses an action.
/// Only `storage::review` can attach a file operation to this snapshot.
pub struct Review {
    /// A bounded program without any file handles or paths.
    pub task: Task,
    /// Facts about the bytes that produced this program.
    pub info: Info,
    /// Optional foreground action. This receipt never enters the interpreter.
    pub portable: Option<Arc<Portable>>,
}
impl Review {
    /// Inspect an immutable task without granting permission to save it.
    pub fn inspect(mut task: Task) -> Result<Self> {
        let info = task.inspect()?;
        // Store only facts derived from this exact immutable source. Public
        // review fields can change without authorizing a different program.
        // If another owner already holds a signal, leave it untouched.
        // Binding can always validate the bytes again on that path.
        if let Some(state) = Arc::get_mut(&mut task.signal) {
            state.reviewed_dialog = DialogImports::checked(&info);
        }
        Ok(Self {
            task,
            info,
            portable: None,
        })
    }
}

/// Host-only permission to create or remove one private program. Fields
/// are deliberately private. The name is chosen from the selected basename
/// and the format from the validated bytes, never from executable metadata.
pub struct Portable {
    target: String,
    remove: bool,
    #[cfg(feature = "storage")]
    selected: Destination,
    #[cfg(feature = "storage")]
    bytes: Arc<Vec<u8>>,
}
impl Portable {
    /// Exact path as shown on the confirmation sheet.
    pub fn target(&self) -> &str {
        &self.target
    }
    /// Resolve one validated candidate in the current profile.
    pub fn installed_path(name: &str) -> Option<String> {
        (candidate(name) && input_name(name)).then(|| alloc::format!("{PORTABLE_DIR}/{name}"))
    }
    /// True only for a review from the installed-program directory.
    pub fn removing(&self) -> bool {
        self.remove
    }
}

pub mod windows;
pub mod wizard;

use alloc::{string::String, sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering};

/// Personal directory for reviewed single-file applications.
pub const PORTABLE_DIR: &str = "/home/user/Portable";
/// Maximum personal launch entries per profile, including all platforms.
pub const MAX_PORTABLE: usize = 24;

/// Maximum length of one immutable executable snapshot.
pub const MAX_FILE: usize = 1024 * 1024;
/// Maximum virtual image bytes, excluding the separate execution stack.
pub const MAX_IMAGE: usize = 4 * 1024 * 1024;
/// Largest explicit standard-input snapshot, including binary data.
pub const MAX_INPUT: usize = 16 * 1024;
/// Maximum size of one text transcript, including both output streams.
pub const MAX_OUTPUT: usize = 16 * 1024;

/// The GUI keeps this receipt on the originating tab. It is never
/// passed to the interpreter, and can be consumed only once.
#[derive(Debug, PartialEq, Eq)]
pub struct Destination {
    path: String,
    session: (usize, u64),
    ancestors: Vec<(u64, u32)>,
    file: Option<(u64, u64, u32)>,
}

/// One interactive command. Only the immutable task leaves the GUI.
pub struct Invocation {
    /// Bounded interpreter input without storage handles or output paths.
    pub task: Task,
    /// An explicit literal > redirection in the user's own home.
    pub destination: Option<Destination>,
}

impl Info {
    /// Architecture decoded from the immutable executable, not the filename.
    pub fn architecture(&self) -> &'static str {
        if self.bits == 32 { "x86" } else { "x86-64" }
    }

    /// File format shown while reviewing this specific executable.
    pub fn title(&self) -> &'static str {
        if self.orbimg {
            return match self.platform {
                Platform::Linux => "ORBIMG · Linux",
                Platform::Windows => "ORBIMG · Windows",
            };
        }
        match (self.platform, self.bits) {
            (Platform::Windows, 32) => "Windows · PE32",
            _ => self.platform.title(),
        }
    }

    /// A Win64 review may offer one named read-only document to an
    /// application that actually imports the corresponding file APIs.
    pub fn accepts_window_document(&self) -> bool {
        self.platform == Platform::Windows
            && self.bits == 64
            && !self.orbimg
            && self.requires_window()
            && self.imports.contains(&"ReadFile")
            && self.imports.iter().any(|name| matches!(*name, "CreateFileA" | "CreateFileW"))
    }

    /// Only the Packages review window may launch a task requiring USER32.
    pub fn requires_window(&self) -> bool {
        self.imports
            .iter()
            .any(|name| matches!(*name, "MessageBoxA" | "MessageBoxW" | "DialogBoxParamW"))
    }
}

/// Supported executable formats and application interfaces.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Platform {
    /// Linux x86-64 command-line conventions.
    Linux,
    /// PE32 or PE32+ Windows executable, console or restricted GUI subsystem.
    Windows,
}
impl Platform {
    /// Short, application-independent label to display on the review sheet.
    pub fn title(self) -> &'static str {
        match self {
            Self::Linux => "Linux · x86-64",
            Self::Windows => "Windows · PE32+",
        }
    }
}

/// Static reasons a program cannot be inspected, accepted or executed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The selected file or a directory component is unavailable.
    Storage,
    /// A personal copy already occupies the requested name.
    Installed,
    /// The selected file or user session changed before confirmation.
    Changed,
    /// A resource bound would be exceeded.
    Limit,
    /// Invalid size, contents, path or argument count.
    Arguments,
    /// Unknown or incomplete file container.
    Format,
    /// Machine type or execution profile unavailable on this device.
    Architecture,
    /// Linux layout requires a runtime outside the selected execution path.
    Dynamic,
    /// Windows DLL, .NET or an unavailable subsystem.
    Subsystem,
    /// Windows imports outside the reviewed allowlist.
    Import,
    /// Mapping permission, range or section overlap rejected.
    Layout,
    /// Target access outside a permitted virtual region.
    Address,
    /// Unsupported instruction, prefix or operand form.
    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    Instruction,
    /// The unsupported iced-x86 Code number from the guest program.
    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    InstructionCode(u16),
    /// Linux syscall number for a rejected request. No arguments are reported.
    LinuxService(u16),
    /// Division by zero or a quotient too large for the guest register.
    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    Division,
    /// Requested guest OS call or descriptor is unavailable.
    Service,
    /// Unsupported binary or control-character output.
    Output,
    /// Instruction count or execution time exhausted.
    Budget,
    /// An interactive GUI program cannot run in a script.
    WindowRequired,
    /// The worker has parked its private state for a local button choice.
    AwaitingUser,
    /// User cancelled the job.
    Cancelled,
}
impl Error {
    /// Include the decoded instruction or system-service identifier. These
    /// belong to the guest and contain no stack or host-memory contents.
    pub fn diagnostic(self, russian: bool) -> String {
        let label = self.describe(russian);
        match self {
            #[cfg(not(any(target_os = "uefi", target_os = "none")))]
            Self::InstructionCode(code) => alloc::format!("{label} · iced-x86 #{code}"),
            Self::LinuxService(number) => alloc::format!("{label} · Linux syscall #{number}"),
            _ => String::from(label),
        }
    }

    /// Short, non-executable text in the selected language. No untrusted
    /// filenames or executable symbols are interpolated into the message.
    pub fn describe(self, russian: bool) -> &'static str {
        let (ru, en) = match self {
            Self::Storage => (
                "Выберите файл в домашней папке",
                "Choose a local file in your home",
            ),
            Self::Installed => (
                "Копия с таким именем уже есть",
                "A copy with this name already exists",
            ),
            Self::Changed => (
                "Файл или профиль изменился. Откройте заново",
                "File or profile changed. Open it again",
            ),
            Self::Limit => (
                "Превышен лимит размера или памяти",
                "Image or memory limit exceeded",
            ),
            Self::Arguments => (
                "Проверьте имя файла и аргументы",
                "Check the file name and arguments",
            ),
            Self::Format => (
                "Нужен консольный ORBIMG, PE32 или PE32+",
                "Expected a console ORBIMG, PE32 or PE32+ executable",
            ),
            #[cfg(all(target_os = "none", target_arch = "aarch64"))]
            Self::Architecture => (
                "На ARM64 нельзя запустить код x86 или x64",
                "Cannot run x86 or x64 code on ARM64",
            ),
            #[cfg(not(all(target_os = "none", target_arch = "aarch64")))]
            Self::Architecture => (
                "Нужен Windows x86/x64 или Linux x86-64",
                "Requires Windows x86/x64 or Linux x86-64",
            ),
            Self::Dynamic => (
                "Требуется импорт статической программы без загрузчика и TLS",
                "Import a static executable without a loader or TLS",
            ),
            Self::Subsystem => (
                "Эта подсистема Windows не поддерживается",
                "This Windows subsystem is not supported",
            ),
            Self::Import => (
                "Программе нужны другие функции Windows",
                "Additional Windows APIs required",
            ),
            Self::Layout => (
                "Неподдерживаемая разметка памяти",
                "Unsupported memory layout",
            ),
            Self::Address => (
                "Доступ вне разрешённой области",
                "Memory access outside the permitted region",
            ),
            #[cfg(not(any(target_os = "uefi", target_os = "none")))]
            Self::Instruction | Self::InstructionCode(_) => (
                "Команда процессора не поддерживается",
                "Unsupported processor instruction",
            ),
            #[cfg(not(any(target_os = "uefi", target_os = "none")))]
            Self::Division => ("Ошибка целочисленного деления", "Integer division fault"),
            Self::Service | Self::LinuxService(_) => (
                "Системная операция недоступна",
                "System operation unavailable",
            ),
            Self::Output => (
                "Допускается только текстовый вывод",
                "Only plain text output is supported",
            ),
            Self::WindowRequired => (
                "Откройте EXE в разделе «Приложения → ПК»",
                "Open the EXE in Packages",
            ),
            Self::AwaitingUser => ("Выберите ответ в окне", "Choose an answer in the window"),
            Self::Budget => ("Достигнут лимит выполнения", "Execution budget exhausted"),
            Self::Cancelled => ("Выполнение отменено", "Execution cancelled"),
        };
        if russian { ru } else { en }
    }
}
type Result<T> = core::result::Result<T, Error>;

/// Structural metadata from a validated executable snapshot. Instruction
/// compatibility can only be determined for the branches actually run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Info {
    /// True for a checked Orbita console image with no source wrapper.
    pub orbimg: bool,
    /// System call and application interface profile.
    pub platform: Platform,
    /// Pointer width in bits. PE32 has 32-bit addresses and a distinct ABI.
    pub bits: u8,
    /// Bytes in this executable on disk.
    pub size: usize,
    /// Total private bytes mapped for the program image.
    pub mapped: usize,
    /// Number of mapped regions.
    pub regions: usize,
    /// Statically recognized system interface or runtime.
    pub interface: &'static str,
    /// Recognized Windows imports, empty on Linux.
    pub imports: Vec<&'static str>,
}

/// A completed, explicitly requested run. Display streams contain no escapes.
/// A literal file redirect can separately consume validated ANSI styling.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Output {
    /// Buffered standard output.
    pub stdout: String,
    /// Buffered diagnostics.
    pub stderr: String,
    /// Reported platform exit code.
    pub code: u32,
    /// Interpreter steps consumed. A repeated instruction or a checked
    /// byte fill may process up to 32 bytes in one step. Zero denotes a
    /// direct CPU launch without instruction counting.
    pub instructions: u32,
    formatted: Option<String>,
}

impl Output {
    /// Wrap already checked text from a trusted text-only producer.
    pub fn plain(stdout: String, stderr: String, code: u32, instructions: u32) -> Self {
        Self { stdout, stderr, code, instructions, formatted: None }
    }

    /// Take the validated file representation exactly once for a literal
    /// redirection. Never forward these bytes to a terminal or command parser.
    pub fn take_file_transcript(&mut self) -> String {
        if let Some(file) = self.formatted.take() {
            self.stdout.clear();
            self.stderr.clear();
            return file;
        }
        self.take_transcript()
    }

    /// Move both display streams into Orbita shell's single text pipe.
    pub fn take_transcript(&mut self) -> String {
        self.formatted = None;
        let mut text = core::mem::take(&mut self.stdout);
        if !self.stderr.is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&self.stderr);
            self.stderr.clear();
        }
        text
    }
}

/// Signal shared by the foreground terminal and its isolated worker.
#[derive(Clone)]
pub struct Cancellation(Arc<InvocationState>);
impl Cancellation {
    /// Ask a worker to stop at the next checkpoint.
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release)
    }
}

// One existing allocation per invocation. Only the cancellation flag can
// change once another owner holds a reference to this state.
#[derive(Default)]
struct InvocationState {
    cancelled: AtomicBool,
    reviewed_dialog: Option<DialogImports>,
}

impl InvocationState {
    fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogImports {
    Prompt,
    Document,
}

impl DialogImports {
    fn checked(info: &Info) -> Option<Self> {
        if info.accepts_window_document() {
            Some(Self::Document)
        } else {
            info.requires_window().then_some(Self::Prompt)
        }
    }
}

fn valid_args(args: &[String], document: Option<&str>) -> bool {
    if args.len() + usize::from(document.is_some()) > 32 {
        return false;
    }
    let mut total = 0;
    for arg in args.iter().map(String::as_str).chain(document) {
        if arg.len() > 512 || !plain(arg) {
            return false;
        }
        total += arg.len();
    }
    total <= 4096
}

struct Selected {
    name: String,
    data: Arc<Vec<u8>>,
}

/// Immutable executable, literal basename and explicitly supplied arguments.
/// Contains no inherited environment, filesystem handles or host capabilities.
#[derive(Clone)]
pub struct Task {
    source: Arc<Vec<u8>>,
    argv: Arc<Vec<String>>,
    stdin: Option<Arc<Vec<u8>>>,
    selected: Option<Arc<Selected>>,
    signal: Arc<InvocationState>,
    window: Option<Arc<dialog::Bridge>>,
}

impl Task {
    /// Capture a program without executing it.
    pub fn new(name: &str, source: Vec<u8>, args: &[String]) -> Result<Self> {
        Self::from_snapshot(name, Arc::new(source), None, args)
    }

    /// Bind literal arguments to this reviewed copy. Every foreground
    /// invocation has a fresh, independent cancellation signal.
    pub fn with_arguments(&self, args: &[String]) -> Result<Self> {
        self.signal.check()?;
        // A grant made for one window invocation is not transferable to
        // a fresh command, including a second invocation of the same PE.
        if self.window.is_some() && self.selected.is_some() {
            return Err(Error::Arguments);
        }
        let mut next =
            Self::from_snapshot(self.name(), self.source.clone(), self.stdin.clone(), args)?;
        next.selected = self.selected.clone();
        // The bytes are identical. Preserve validated imports while
        // keeping the cancellation flag private to this new invocation.
        if let Some(imports) = self.signal.reviewed_dialog
            && let Some(state) = Arc::get_mut(&mut next.signal)
        {
            state.reviewed_dialog = Some(imports);
        }
        Ok(next)
    }

    fn from_snapshot(
        name: &str,
        source: Arc<Vec<u8>>,
        stdin: Option<Arc<Vec<u8>>>,
        args: &[String],
    ) -> Result<Self> {
        if source.len() > MAX_FILE {
            return Err(Error::Limit);
        }
        if name.len() > 128
            || matches!(name, "" | "." | "..")
            || name.contains(['/', '\\'])
            || !plain(name)
            || !valid_args(args, None)
        {
            return Err(Error::Arguments);
        }
        let mut argv = Vec::with_capacity(args.len() + 1);
        argv.push(String::from(name));
        argv.extend_from_slice(args);
        Ok(Self {
            source,
            argv: Arc::new(argv),
            stdin,
            selected: None,
            window: None,
            signal: Arc::new(InvocationState::default()),
        })
    }
    /// Attach an explicitly selected stream, never an OS file, path or handle.
    /// Without this request the program receives end-of-file immediately.
    pub fn with_stdin(mut self, bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() > MAX_INPUT {
            return Err(Error::Limit);
        }
        if self.selected.is_some() || self.window.is_some() {
            return Err(Error::Arguments);
        }
        self.stdin = Some(Arc::new(bytes));
        Ok(self)
    }

    /// Attach one named, read-only memory snapshot for a Windows utility.
    /// The file must be explicitly selected and cannot accompany stdin.
    /// Its original path and any parent directory are never visible.
    pub fn with_input(mut self, name: &str, data: Vec<u8>) -> Result<Self> {
        self.signal.check()?;
        if data.len() > MAX_INPUT {
            return Err(Error::Limit);
        }
        if self.selected.is_some()
            || self.stdin.is_some()
            || self.window.is_some()
            || !input_name(name)
        {
            return Err(Error::Arguments);
        }
        if self.inspect()?.platform != Platform::Windows {
            return Err(Error::Service);
        }
        self.selected = Some(Arc::new(Selected {
            name: String::from(name),
            data: Arc::new(data),
        }));
        Ok(self)
    }

    /// Validate format, architecture, ranges and imports only. Does not
    /// initialize the processor or send any events.
    pub fn inspect(&self) -> Result<Info> {
        if self.source.starts_with(b"ORBIMG") {
            return native::inspect_image(&self.source);
        }
        Ok(image::Plan::read(&self.source)?.info(self.source.len()))
    }
    /// Confirm that a foreground file grant is still bound to the
    /// immutable executable that was originally reviewed.
    pub fn same_source(&self, version: &Arc<Vec<u8>>) -> bool {
        Arc::ptr_eq(&self.source, version)
    }
    /// Reviewed file name without the private home path.
    pub fn name(&self) -> &str {
        &self.argv[0]
    }
    /// A cancellation handle independent of worker ownership.
    pub fn cancellation(&self) -> Cancellation {
        Cancellation(self.signal.clone())
    }
    /// Consume one explicit request with the background execution budget.
    pub fn run(self) -> Result<Output> {
        self.execute(65536)
    }
    /// Short execution for inline scripts and single-core UI fallback.
    /// A caller without an explicit window binding cannot enter USER32.
    pub fn run_inline(self) -> Result<Output> {
        self.execute(4096)
    }
    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    fn execute(self, budget: u32) -> Result<Output> {
        cpu::run(self, budget)
    }

    #[cfg(any(target_os = "uefi", target_os = "none"))]
    fn execute(self, _budget: u32) -> Result<Output> {
        // A caller without a registered native launcher cannot run code.
        // ARM devices have no x86 fallback.
        Err(Error::Architecture)
    }
}

/// File manager association only. A recognized suffix is never taken as
/// evidence that a file may execute. The review validates the actual bytes.
pub fn candidate(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| {
            ["exe", "orbimg"].iter().any(|e| ext.eq_ignore_ascii_case(e))
        })
}

/// Check the literal home path before handing it to a profile filesystem.
/// The storage adapter additionally checks each directory and inode kind.
pub fn user_path(path: &str) -> bool {
    path.len() <= 1024
        && path.starts_with("/home/user/")
        && plain(path)
        && path.split('/').count() <= 22
        && !path.contains('\\')
        && !path[1..].split('/').any(|s| matches!(s, "" | "." | ".."))
}

fn input_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 128
        || !plain(name)
        || name.starts_with(['.', ' '])
        || name.ends_with(['.', ' '])
        || name.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return false;
    }
    let device = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    !matches!(
        device,
        Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
    )
}

fn plain(value: &str) -> bool {
    !value
        .chars()
        .any(|ch| ch.is_control() || matches!(ch,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

#[cfg(test)]
mod tests;
