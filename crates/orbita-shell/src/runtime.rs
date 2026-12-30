mod accounts;
mod permissions;
mod links;
pub(crate) mod question;
pub use question::{Question, TerminalInput};
#[cfg(test)]
mod batch_tests;
mod vpn;
pub use vpn::VpnCommand;
mod android;
mod compat;
mod folder;
mod transport;
pub use transport::{WindowRead, WindowSource, WindowTurn};
mod javascript;
pub use compat::{interactive_compat, interactive_compat_job};
mod extensions;
mod java;
pub use java::interactive_java;
mod actions;

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::sync::Arc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Write;

use orbita_core::builtin_apps;
use orbita_fs::diskfs::manual_packages::PackageName;
use orbita_fs::{DirectoryOpenOptions, FileOpenOptions, FilesystemVolume, FsError, MemoryVolume, VolumeInspector};

use crate::command::{CommandArg, RedirectKind, ShellScript, SimpleCommand};
use crate::{ParseError, ShellParser};

pub trait ShellOutput {
    fn write_line(&mut self, line: &str);
    /// A command that already supplies its own line endings. A terminal
    /// displays lines, but a script can forward the original stream.
    fn write_stream(&mut self, text: &str) {
        for line in text.lines() {
            self.write_line(line);
        }
    }
    /// A short, sanitized process diagnostic. Never merge it into stdout,
    /// even if the command has been piped or redirected to a file.
    fn diagnostic(&mut self, _message: &str) {}
    fn set_status(&mut self, status: &str);
    fn clear(&mut self);
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ShellSystemInfo {
    pub uname: String,
    pub gpu: String,
    pub memory: String,
    pub resolution: String,
    pub logical_cpus: u32,
}

impl ShellSystemInfo {
    pub fn new(
        uname: impl Into<String>,
        gpu: impl Into<String>,
        memory: impl Into<String>,
        resolution: impl Into<String>,
        logical_cpus: u32,
    ) -> Self {
        Self {
            uname: uname.into(),
            gpu: gpu.into(),
            memory: memory.into(),
            resolution: resolution.into(),
            logical_cpus,
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ShellEnvironment {
    identity: Option<accounts::Identity>,
    interactive_accounts: bool,
    source_depth: usize,
    account_request: Option<String>,
    ui_actions: alloc::collections::VecDeque<(String, Vec<String>)>,
    cwd: String,
    history: Vec<String>,
    vars: BTreeMap<String, String>,
    functions: BTreeMap<String, String>,
    last_status: u32,
    system: ShellSystemInfo,
    active_app: String,
}

impl ShellEnvironment {
    pub fn new(system: ShellSystemInfo) -> Self {
        let mut vars = BTreeMap::new();
        vars.insert(String::from("HOME"), String::from("/home/user"));
        vars.insert(String::from("PWD"), String::from("/"));
        vars.insert(String::from("USER"), String::from("user"));
        vars.insert(String::from("SHELL"), String::from("/bin/orbita-sh"));
        vars.insert(String::from("PATH"), String::from("/usr/bin:/bin:/opt/toolchains/bin"));
        vars.insert(String::from("TERM"), String::from("orbita-framebuffer"));
        vars.insert(String::from("LANG"), String::from("C.UTF-8"));

        Self {
            identity: None,
            interactive_accounts: false,
            source_depth: 0,
            account_request: None,
            ui_actions: alloc::collections::VecDeque::new(),
            cwd: String::from("/"),
            history: Vec::new(),
            vars,
            functions: BTreeMap::new(),
            last_status: 0,
            system,
            active_app: String::from("terminal"),
        }
    }

    /// Defines (or replaces) a shell function body (scripting language).
    pub fn set_function(&mut self, name: impl Into<String>, body: impl Into<String>) {
        self.functions.insert(name.into(), body.into());
    }

    /// Looks up a function definition.
    pub fn function(&self, name: &str) -> Option<&str> {
        self.functions.get(name).map(String::as_str)
    }

    pub fn cwd(&self) -> &str {
        self.cwd.as_str()
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    pub fn last_status(&self) -> u32 {
        self.last_status
    }

    pub fn set_last_status(&mut self, status: u32) {
        self.last_status = status;
    }

    pub fn set_var(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.vars.insert(name.into(), value.into());
    }

    pub fn vars(&self) -> &BTreeMap<String, String> {
        &self.vars
    }

    pub fn active_app(&self) -> &str {
        self.active_app.as_str()
    }

    pub fn set_active_app(&mut self, id: impl Into<String>) {
        self.active_app = id.into();
    }

    pub fn set_cwd(&mut self, cwd: impl Into<String>) {
        self.cwd = cwd.into();
        self.sync_pwd();
    }

    /// Exchanges the current directory with a terminal's saved directory.
    ///
    /// `cwd` is an owned absolute path; after the exchange it holds the
    /// previous directory. Updates `PWD` alongside the internal directory.
    /// Path existence must be checked by the caller when opening a session.
    ///
    /// ```
    /// use orbita_shell::{ShellEnvironment, ShellSystemInfo};
    /// let mut shell = ShellEnvironment::new(ShellSystemInfo::new("OS", "GPU", "RAM", "auto", 1));
    /// let mut window = "/work".to_string();
    /// shell.swap_cwd(&mut window);
    /// assert_eq!(shell.cwd(), "/work");
    /// assert_eq!(window, "/");
    /// ```
    pub fn swap_cwd(&mut self, cwd: &mut String) {
        core::mem::swap(&mut self.cwd, cwd);
        self.sync_pwd();
    }

    fn sync_pwd(&mut self) {
        self.vars.insert(String::from("PWD"), self.cwd.clone());
    }
}

/// Storage outcome for a manually installed image.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManualRemoval {
    /// No authoritative image was installed.
    Absent,
    /// The manual image was removed.
    Removed,
    /// Removed from inventory; backing-sector reclaim needs maintenance.
    ReclaimDeferred,
}

/// Cooperative download control. Ticket identifiers are private to the host.
#[derive(Debug, Eq, PartialEq)]
pub enum FetchCommand<'a> {
    /// Start a download of the supplied HTTP URL.
    Start(&'a str),
    /// Measure a complete transfer, without retaining its body.
    Measure(&'a str),
    /// Report progress without consuming the result.
    Poll,
    /// Save a completed 2xx response at an absolute path.
    Save(String),
    /// Cancel the shell download or clear the previous response.
    Cancel,
}

/// Explicit operations on the machine's built-in HTTP listener.
#[derive(Debug, Eq, PartialEq)]
pub enum ServerCommand {
    /// Listen on loopback unless the Ethernet interface is explicitly selected.
    Start {
        /// Non-zero TCP port.
        port: u16,
        /// Bind the active Ethernet address.
        lan: bool,
    },
    /// Stop the service and discard the published file.
    Stop,
    /// Query live state and traffic counters.
    Status,
    /// Snapshot one file identified by its resolved absolute path.
    Publish(String),
}

/// A single completed foreground program. Bytes are decoded only at the
/// terminal or by a text-only builtin. Diagnostics never enter a pipeline.
pub struct ConsoleOutput {
    /// Process exit code.
    pub status: i32,
    /// Original bytes sent to descriptor 1.
    pub stdout: Vec<u8>,
    /// Original bytes sent to descriptor 2.
    pub stderr: Vec<u8>,
}

/// Kernel-side services the shell can invoke.
///
/// Implemented by the kernel terminal host: native application execution
/// (`run`), the process table (`ps`), and live networking (`ping`).
/// Keeping this as a trait keeps `orbita-shell` a pure `no_std` library
/// with no dependency on kernel internals.
pub trait ShellHost {
    /// Run a local, administrator-authorized VPN operation.
    fn vpn(&mut self, _fs: &MemoryVolume, _command: VpnCommand<'_>) -> Result<String, String> {
        Err(String::from("network service unavailable"))
    }

    /// Submit the Orbita VM graphics diagnostic and report guest-verified pixels.
    fn vm_gpu_test(&mut self) -> Result<String, String> {
        Err(String::from("vmgpu: requires Orbita VM"))
    }
    /// Execute an installed native application image. Returns its exit
    /// code and captured stdout lines.
    fn exec_app(&mut self, env: &mut ShellEnvironment, fs: &mut MemoryVolume, path: &str, args: &[String])
        -> Result<(i32, String), String>;
    /// Start a reviewed, immutable console task if the host supports it.
    /// A native failure is final. In particular it must never replay input.
    fn exec_reviewed(&mut self, _task: &orbita_compat::Task)
        -> Option<Result<orbita_compat::Output, orbita_compat::Error>>
    {
        None
    }

    /// Sample the optional test clock before acquiring the selected file
    /// version. Never include paths or arguments in a timing record.
    #[cfg(feature = "source-plan")]
    fn direct_start_us(&self) -> Option<u64> { None }

    /// End the sample when direct dispatch has returned to the shell,
    /// before redirecting command output or formatting the prompt.
    #[cfg(feature = "source-plan")]
    fn direct_finished(&mut self, _begin_us: u64) {}

    /// A script fallback must not lend its sample to nested commands.
    #[cfg(feature = "source-plan")]
    fn direct_discarded(&mut self) {}

    /// Only an explicit foreground path can request a source reader.
    /// The host independently checks file authority and reader provenance.
    #[cfg(feature = "source-plan")]
    fn exec_source(
        &mut self, _env: &ShellEnvironment, _fs: &mut MemoryVolume, _path: &str,
        _source: Arc<Vec<u8>>, _args: &[String], _stdin: Option<Arc<Vec<u8>>>,
    ) -> Result<ConsoleOutput, String> {
        Err("run: source reader unavailable".into())
    }

    /// Execute one raw Win64 console image with only a selected directory.
    /// No shell volume, environment, input or other desktop roots are passed.
    fn exec_folder_console(
        &mut self, _files: orbita_fs::DesktopFiles<'_>, _name: &str,
        _image: orbita_compat::native::image::ConsoleImage<'_>, _args: &[String],
    ) -> Result<ConsoleOutput, String> {
        Err("run: scoped Windows console unavailable".into())
    }

    /// Execute a checked foreground ORBIMG or Win64 executable. The
    /// version and mapping refer to the same immutable source file.
    /// The live volume is borrowed only for foreground execution.
    /// Only hosts without a direct process facility should return None.
    fn exec_console(
        &mut self, _env: &ShellEnvironment, _fs: &mut MemoryVolume, _path: &str,
        _image: orbita_compat::native::image::ConsoleImage<'_>, _args: &[String],
        _stdin: Option<Arc<Vec<u8>>>,
    ) -> Option<Result<ConsoleOutput, String>> {
        None
    }

    /// Run one V8 terminal request in a private process. The immutable
    /// buffer contains a library length, that library and the script.
    /// The caller cannot select a different worker image or pass a handle.
    fn exec_javascript(&mut self, _expression: bool, _input: Arc<Vec<u8>>)
        -> Result<ConsoleOutput, String>
    {
        Err("js: native V8 console unavailable".into())
    }

    /// Execute a foreground v5 command with its own immutable modules.
    /// The kernel validates every mapping against this exact version.
    /// The foreground host borrows the live shell volume for the duration
    /// of this call. Resolve relative file operations from `env.cwd()`.
    /// Return the exit status, standard output and separate diagnostics.
    fn exec_bundle(
        &mut self, _env: &ShellEnvironment, _fs: &mut MemoryVolume, _path: &str,
        _version: Arc<Vec<u8>>, _args: &[String], _stdin: Option<Arc<Vec<u8>>>,
    ) -> Result<ConsoleOutput, String> {
        Err("run: ORBIMG command execution unavailable".into())
    }

    /// Submit a pinned home executable to the one-shot reader. The host
    /// must verify this exact version and the owner's execution rights.
    /// There is no fallback to a package or inherited directory authority.
    /// An explicit directory is passed separately and rebound on each turn.
    #[cfg(feature = "source-window")]
    fn start_source_window(
        &mut self, _env: &ShellEnvironment, _fs: &mut MemoryVolume, _path: &str,
        _version: Arc<Vec<u8>>, _args: &[String], _folder: Option<orbita_fs::DesktopGrant>,
    ) -> Result<(i32, String), String> {
        Err("bg: source window unavailable".into())
    }

    /// Deliver only a validated, immutable range source. The host must
    /// verify the boot volume identity before any reads and again on entry.
    #[cfg(feature = "source-desktop-disk")]
    fn start_mounted_window(
        &mut self, _env: &ShellEnvironment, _fs: &mut MemoryVolume, _path: &str,
        _source: Arc<dyn orbita_fs::FileSource>, _args: &[String], _folder: Option<orbita_fs::DesktopGrant>,
    ) -> Result<(i32, String), String> {
        Err("bg: mounted window unavailable".into())
    }

    /// Select when to read a literal file. The default host completes
    /// admission synchronously. A desktop may instead own the read in a job.
    fn open_window(
        &mut self, env: &ShellEnvironment, fs: &MemoryVolume, source: WindowSource<'_>,
        args: &[String], folder: Option<orbita_fs::DesktopGrant>,
    ) -> Result<(i32, String), String> {
        self.start_window(env, fs, source.load()?, args, folder)
    }

    /// Queue an offline Wayland window with the exact v5 image. An explicit
    /// directory grant never implies network or registered profile rights.
    fn start_window(
        &mut self, _env: &ShellEnvironment, _fs: &MemoryVolume, _version: Arc<Vec<u8>>,
        _args: &[String], _folder: Option<orbita_fs::DesktopGrant>,
    ) -> Result<(i32, String), String> {
        Err("bg: Wayland window service unavailable".into())
    }

    /// Query the boot medium chosen by the kernel, without reading the
    /// application. A file in the writable namespace never grants access.
    fn telegram_registered(&self, _fs: &MemoryVolume) -> bool {
        false
    }

    /// Open the pinned Telegram desktop as a background job. A TCP
    /// grant never becomes part of an argument vector.
    fn start_telegram(&mut self, _env: &ShellEnvironment, _fs: &mut MemoryVolume, _tcp: bool)
        -> Result<(i32, String), String>
    {
        Err("Telegram desktop profile unavailable".into())
    }

    /// Start the registered offline Telegram window with the exact data
    /// folder selected by the user. A host without this facility must fail.
    fn start_telegram_in(
        &mut self, _env: &ShellEnvironment, _fs: &mut MemoryVolume, _grant: orbita_fs::DesktopGrant,
    ) -> Result<(i32, String), String> {
        Err("Telegram data directory unavailable".into())
    }

    /// Select asynchronous launches for one command when the desktop owns a pump.
    fn background(&mut self, _enabled: bool) -> bool { false }
    /// Current native job or the most recently collected result.
    fn jobs(&self) -> String { String::from("idle") }

    /// Get or modify a preference on the desktop that launched this shell.
    fn preference(&mut self, _key: &str, _value: Option<&str>) -> Result<String, &'static str> {
        Err("desktop session unavailable")
    }

    /// Query the portable disk, or ask the desktop to flush its latest state.
    fn usb_profile(&self, _operation: &str) -> Result<String, &'static str> {
        Err("USB profile requires Orbita Live")
    }
    /// Return authoritative package names, or None in volatile mode.
    fn manual_packages(&mut self) -> Option<Vec<String>> { None }
    /// Validate and save a named delivery image to persistent storage.
    fn install_manual(&mut self, _name: PackageName<'_>, _bytes: &[u8]) -> Result<(), String> {
        Err(String::from("manual package storage unavailable"))
    }
    /// Unpublish a named persistent package and report the removal outcome.
    fn remove_manual(&mut self, _name: PackageName<'_>) -> Result<ManualRemoval, String> {
        Ok(ManualRemoval::Absent)
    }
    /// Commit a pinned delivery version. Hosts that do not retain file versions
    /// receive the same checked bytes through the original slice interface.
    fn install_manual_version(&mut self, name: PackageName<'_>, bytes: alloc::sync::Arc<Vec<u8>>) -> Result<(), String> {
        self.install_manual(name, &bytes)
    }
    /// Execute a checked image from the authoritative store. Return None only
    /// when no such image exists or this host uses volatile installation.
    fn exec_manual(
        &mut self, _fs: &mut MemoryVolume, _name: PackageName<'_>, _env: &ShellEnvironment, _args: &[String],
    ) -> Result<Option<(i32, String)>, String> { Ok(None) }
    /// Snapshot of the process table (pid, name, state) for `ps`.
    fn process_rows(&mut self) -> Vec<(u32, String, String)>;
    /// Control only the shell download, never another application's ticket.
    fn fetch(&mut self, _fs: &mut MemoryVolume, _command: FetchCommand<'_>) -> Result<String, String> {
        Err(String::from("HTTP client unavailable"))
    }
    /// Control the built-in HTTP service without starting an application.
    fn server(&mut self, _fs: &mut MemoryVolume, _command: ServerCommand) -> Result<String, String> {
        Err(String::from("HTTP service unavailable"))
    }
    /// Snapshot the running network stack when one is installed.
    fn network_status(&self) -> Option<String> { None }
    /// Send one ICMP echo request. The result controls the shell exit status.
    fn ping(&mut self, target: &str) -> Result<String, String>;
}

/// A [`ShellHost`] used in tests/offline contexts: every service is
/// reported as unavailable instead of silently succeeding.
pub struct NoopShellHost;

impl ShellHost for NoopShellHost {
    fn exec_app(
        &mut self,
        _env: &mut ShellEnvironment,
        _fs: &mut MemoryVolume,
        _path: &str,
        _args: &[String],
    ) -> Result<(i32, String), String> {
        Err(String::from("run: process loader unavailable"))
    }

    fn process_rows(&mut self) -> Vec<(u32, String, String)> {
        Vec::new()
    }

    fn ping(&mut self, _target: &str) -> Result<String, String> {
        Err(String::from("ping: network unreachable"))
    }
}

pub struct ShellRuntime {
    pub(crate) parser: ShellParser,
}

impl ShellRuntime {
    pub const fn new() -> Self {
        Self {
            parser: ShellParser::new(),
        }
    }

    pub fn execute_line<O: ShellOutput>(
        &self,
        env: &mut ShellEnvironment,
        fs: &mut MemoryVolume,
        output: &mut O,
        host: &mut dyn ShellHost,
        input: &str,
    ) {
        // The global history is independent of the graphical tab history.
        // Never repeat a directly supplied download URL in either one.
        let mut words = input.split_whitespace();
        let private = match words.next() {
            Some("account" | "su" | "passwd" | "download" | "speedtest") => true,
            Some("fetch") => matches!(words.next(), Some("measure" | "start")),
            _ => false,
        };
        if !private {
            env.history.push(input.to_string());
        }
        match self.parser.parse_script(input) {
            Ok(script) => {
                let launch = if folder::literal(env, &script) {
                    Launch::DesktopFolder
                } else {
                    compat::line_launch(env, &script)
                };
                self.execute_substituted(env, fs, output, host, &script, 0, launch, false);
            }
            Err(error) => {
                output.write_line(&format!("parse error: {:?}", error));
                output.set_status("parse error");
                env.last_status = 2;
            }
        }
    }

    pub fn execute_script_text<O: ShellOutput>(
        &self,
        env: &mut ShellEnvironment,
        fs: &mut MemoryVolume,
        output: &mut O,
        host: &mut dyn ShellHost,
        input: &str,
    ) -> Result<(), ParseError> {
        let script = self.parser.parse_script(input)?;
        self.execute_script(env, fs, output, host, &script, false);
        Ok(())
    }

    pub(crate) fn execute_script<O: ShellOutput>(
        &self,
        env: &mut ShellEnvironment,
        fs: &mut MemoryVolume,
        output: &mut O,
        host: &mut dyn ShellHost,
        script: &ShellScript,
        errexit: bool,
    ) -> bool {
        self.execute_substituted(env, fs, output, host, script, 0, Launch::Foreground, errexit)
    }

    /// Depth-carrying executor: pipelines inside `$( … )` substitutions
    /// run through here so nested substitutions stay bounded.
    fn execute_substituted<O: ShellOutput>(
        &self,
        env: &mut ShellEnvironment,
        fs: &mut MemoryVolume,
        output: &mut O,
        host: &mut dyn ShellHost,
        script: &ShellScript,
        depth: u32,
        launch: Launch,
        errexit: bool,
    ) -> bool {
        let mut pipelines = script.pipelines.iter().peekable();
        while let Some(pipeline) = pipelines.next() {
            // `&&` / `||` statement chaining (scripting language).
            match pipeline.connector {
                crate::command::Connector::And if env.last_status != 0 => continue,
                crate::command::Connector::Or if env.last_status == 0 => continue,
                _ => {}
            }
            // Only the final unnegated pipeline in an AND/OR list can
            // stop a script. A skipped alternative stays skipped.
            let stop_on_error = errexit && !pipeline.negated
                && pipelines.peek().is_none_or(|next| next.connector == crate::command::Connector::Always);
            let mut stdin = None;
            let last_index = pipeline.commands.len().saturating_sub(1);
            for (index, command) in pipeline.commands.iter().enumerate() {
                let final_stage = index == last_index;
                let mut result = self.execute_command_at_depth(
                    env, fs, host, command, stdin.take(), depth, launch,
                );
                env.last_status = result.status;
                if command.discard_stderr {
                    if result.builtin_error {
                        result.stdout.clear();
                    }
                    if result.diagnostic.is_some() {
                        result.status_text = None;
                    }
                } else {
                    if let Some(message) = result.diagnostic.as_deref() {
                        output.diagnostic(message);
                    }
                    if command.stdout_to_stderr {
                        if let Some(message) = transport::diagnostic_line(&result.stdout) {
                            output.diagnostic(&message);
                        }
                        result.stdout.clear();
                    }
                }

                if let Err(message) = apply_redirections(env, fs, command, &result.stdout) {
                    output.write_line(&message);
                    output.set_status("redirection failed");
                    env.last_status = 1;
                    return stop_on_error;
                }

                if final_stage && !has_stdout_redirect(command) {
                    if result.clear_screen {
                        output.clear();
                    }
                    let text = String::from_utf8_lossy(&result.stdout);
                    match command.name.as_ref().map(|name| name.word.as_str()) {
                        Some("cat" | "compat" | "sh" | "source" | "bash" | ".") => {
                            output.write_stream(&text);
                        }
                        Some("echo") if result.stdout.is_empty() => output.write_line(""),
                        _ => emit_text(output, &text),
                    }
                    output.set_status(result.status_text.as_deref().unwrap_or("ok"));
                }

                if !final_stage && !has_stdout_redirect(command) {
                    stdin = Some(Arc::new(result.stdout));
                }
            }
            if pipeline.negated {
                env.last_status = u32::from(env.last_status == 0);
            }
            if stop_on_error && env.last_status != 0 {
                return true;
            }
        }
        false
    }

    /// Depth-tracked command executor: `$( )` substitutions recurse
    /// through here (top level enters with depth 0).
    fn execute_command_at_depth(
        &self,
        env: &mut ShellEnvironment,
        fs: &mut MemoryVolume,
        host: &mut dyn ShellHost,
        command: &SimpleCommand,
        pipeline_input: Option<Arc<Vec<u8>>>,
        depth: u32,
        launch: Launch,
    ) -> CommandResult {
        let mut scoped = env.vars.clone();
        for assignment in &command.assignments {
            let value =
                expand_arg_with_substitution(self, env, fs, host, &assignment.value, &scoped, depth);
            scoped.insert(assignment.name.clone(), value.clone());
            if command.name.is_none() {
                env.vars.insert(assignment.name.clone(), value);
            }
        }

        let stdin = match read_stdin(env, fs, command, pipeline_input) {
            Ok(stdin) => stdin,
            Err(message) => return CommandResult::err(&message, Some(String::from("redirect failed"))),
        };

        let Some(name) = command.name.as_ref() else {
            env.sync_pwd();
            return CommandResult::ok(String::new(), Some(String::from("ok")));
        };

        // A computed name is still one word. Never re-parse it as a new
        // pipeline or infer interactive grants from its expanded text.
        let expanded;
        let name = if command.expand_name {
            expanded = crate::command::CommandName::new(expand_argument_from(
                env, &scoped, &CommandArg::new(name.word.clone(), true, true),
            ));
            &expanded
        } else {
            name
        };
        let mut args = Vec::new();
        for arg in &command.args {
            // A standalone null-command default, e.g. : "${DIR:=$HOME/tmp}".
            // Expand only if needed. An existing nonempty value wins.
            if name.word == ":" && arg.expand
                && let Some((key, fallback)) = arg.word.strip_prefix("${")
                    .and_then(|text| text.strip_suffix('}'))
                    .and_then(|text| text.split_once(":="))
                && is_identifier(key)
            {
                if scoped.get(key).is_none_or(String::is_empty) {
                    let value = expand_argument_from(env, &scoped, &CommandArg::new(fallback, true, true));
                    env.set_var(key, &value);
                    scoped.insert(key.into(), value);
                }
                continue;
            }
            args.push(expand_arg_with_substitution(self, env, fs, host, arg, &scoped, depth));
        }

        let input = stdin.as_deref().map_or(&[][..], Vec::as_slice);
        let text = || String::from_utf8_lossy(input);
        let result = match name.word.as_str() {
            "help" => help_text(&args),
            "table" => command_table(env, fs, &args, &text()),
            "android" => android::command(env, fs, &args),
            "compat" => compat::command(env, fs, &args, host),
            "java" => java::command(env, fs, &args),
            "ui" if matches!(args.first().map(String::as_str), Some("path" | "edit" | "reset")) => match crate::design::command(fs, &args) {
                Ok(path) => CommandResult::ok(path, None),
                Err(message) => CommandResult::err(message, None),
            },
            "module" if args.first().is_some_and(|verb| verb == "eval") => {
                extensions::evaluate(fs, &args[1..])
            }
            "ui" | "module" | "developer" | "center" | "icon" | "icons" | "glass" | "sensors" => {
                actions::command(env, name.word.as_str(), &args)
            }
            "whoami" | "id" | "lock" | "su" | "passwd" | "account" => {
                accounts::command(env, name.word.as_str(), &args)
            }
            "clear" => CommandResult::clear(),
            "pwd" => CommandResult::ok(env.cwd().to_string(), Some(String::from("ok"))),
            "cd" => command_cd(env, fs, args.first().map(String::as_str).unwrap_or("/")),
            "ls" => command_ls(env, fs, args.first().map(String::as_str).unwrap_or(".")),
            "lsroot" => command_ls(env, fs, "/"),
            "cat" => command_cat(env, fs, &args, input),
            "ln" | "readlink" => links::command(env, fs, &name.word, &args),
            "chmod" => permissions::command(env, fs, &args),
            "touch" => command_touch(env, fs, &args),
            "mkdir" => command_mkdir(env, fs, &args),
            "write" => command_write(env, fs, &args, input, false),
            "append" => command_write(env, fs, &args, input, true),
            "rm" => command_rm(env, fs, &args),
            "mv" => command_mv(env, fs, &args),
            "cp" => command_cp(env, fs, &args),
            "df" => command_df(fs),
            "echo" => CommandResult::ok(args.join(" "), Some(String::from("ok"))),
            "history" => CommandResult::ok(env.history().join("\n"), Some(String::from("ok"))),
            "uname" => CommandResult::ok(env.system.uname.clone(), Some(String::from("ok"))),
            "meminfo" => command_meminfo(env, fs),
            "vmgpu" if args.is_empty() => match host.vm_gpu_test() {
                Ok(line) => CommandResult::ok(line, None),
                Err(message) => CommandResult::err(&message, None),
            },
            "gpuinfo" => CommandResult::ok(env.system.gpu.clone(), Some(String::from("ok"))),
            "apps" => command_apps(fs),
            "services" => command_services(fs),
            "svcrun" => command_config_file(fs, "/run/services/status.toml", "svcrun"),
            "events" => command_config_file(fs, "/run/events.log", "events"),
            "desktop" => command_config_file(fs, "/run/desktop/session.toml", "desktop"),
            "prefs" if (1..=2).contains(&args.len()) => match host.preference(&args[0], args.get(1).map(String::as_str)) {
                Ok(value) => CommandResult::ok(value, Some(String::from("ok"))),
                Err(message) => CommandResult::err(&format!("prefs: {message}"), Some(String::from("prefs failed"))),
            },
            "prefs" => CommandResult::err("usage: prefs NAME [VALUE]", None),
            "launch" => command_launch(env, &args),
            "toolchains" => command_config_file(fs, "/etc/toolchains.toml", "toolchains"),
            "netcfg" => command_netcfg(fs, host),
            "ifconfig" if args.is_empty() => match host.network_status() {
                Some(status) => CommandResult::ok(status, Some(String::from("ok"))),
                None => CommandResult::err("ifconfig: no running stack", Some(String::from("ifconfig failed"))),
            },
            "ifconfig" => CommandResult::err("ifconfig: read-only, usage ifconfig", Some(String::from("ifconfig failed"))),
            "vpn" => vpn::command(env, fs, host, &args),
            "ping" => command_ping(host, &args),
            "fetch" => command_fetch(env, fs, host, &args),
            "server" => command_server(env, fs, host, &args),
            "pkg" | "apt" | "apt-get" | "apk" | "pacman" | "dnf" => {
                command_package_manager(fs, host, name.word.as_str(), &args, env.can_administer())
            }
            "run" if matches!(&args[..], [app, flag, ..] if app == "browser" && flag == "--js") =>
                javascript::run(env, fs, host, &args[2..], stdin),
            "run" => command_run(env, fs, host, &args, launch, stdin),
            profile if transport::profile(profile) => {
                let mut literal = Vec::with_capacity(args.len() + 1);
                literal.push(name.word.clone());
                literal.extend(args);
                command_run(env, fs, host, &literal, Launch::Foreground, stdin)
            }
            "cc" => {
                let mut launch = Vec::from([String::from("cc")]);
                launch.extend(args.iter().cloned());
                command_run(env, fs, host, &launch, Launch::Foreground, stdin)
            }
            "js" => javascript::run(env, fs, host, &args, stdin),
            "ports" => {
                let wait = args.first().is_some_and(|s| s == "--wait");
                // Network checks can take many seconds. The desktop may run
                // them independently. Scripts can request a blocking result.
                let background = !wait
                    && matches!(args.first().map(String::as_str), Some("get" | "check" | "build" | "source"))
                    && host.background(true);
                let mut launch = Vec::from([String::from("browser"), String::from("--ports")]);
                launch.extend(args.iter().skip(usize::from(wait)).cloned());
                let mode = if background { Launch::Background } else { Launch::Foreground };
                let mut result = command_run(env, fs, host, &launch, mode, stdin);
                if background {
                    host.background(false);
                    if result.status == 0 { result.stdout.extend_from_slice(b"\nports: jobs"); }
                }
                result
            }
            "jobs" => CommandResult::ok(host.jobs(), None),
            "usb" => {
                let operation = match args.first().map(String::as_str) {
                    None => "status",
                    Some(op @ ("status" | "sync" | "eject" | "devices")) if args.len() == 1 => op,
                    _ => return CommandResult::err("usb [status|sync|eject|devices]", None),
                };
                match host.usb_profile(operation) {
                    Ok(line) => CommandResult::ok(line, None),
                    Err(message) => CommandResult::err(message, None),
                }
            }
            "bg" => {
                if !host.background(true) {
                    return CommandResult::err("bg: desktop unavailable", None);
                }
                let result = command_run(env, fs, host, &args, Launch::Background, stdin);
                host.background(false);
                result
            }
            "ps" => command_ps(host),
            "which" | "type" => command_which(env, fs, host, &args),
            // Only a foreground terminal can suspend a supported question.
            // A script, file or pipeline cannot provide its own reply.
            "yad" => CommandResult::err("yad: interactive plain question required", None),
            "command" if args.len() == 2 && args[0] == "-v" => {
                if builtin_command_names().contains(&args[1].as_str()) {
                    CommandResult::ok(args[1].clone(), None)
                } else {
                    let found = command_which(env, fs, host, &args[1..]);
                    if found.status == 0 { found } else { CommandResult::err("", None) }
                }
            }
            "command" => CommandResult::err("usage: command -v NAME", None),
            "motd" => command_cat(env, fs, &[String::from("/etc/motd")], b""),
            "env" => command_env(env),
            "set" | "export" => command_export(env, &args),
            ":" | "true" => CommandResult::ok(String::new(), Some(String::from("ok"))),
            "false" => CommandResult::err("false", Some(String::from("false"))),
            "grep" => command_grep(&args, &text()),
            "wc" => command_wc(&text()),
            "head" => command_head(&args, &text()),
            "tail" => command_tail(&args, &text()),
            "test" => command_test(env, fs, &args),
            "[" => {
                // `[ expr ]` — drop the closing bracket, keep the test.
                let mut expr = args.clone();
                if expr.last().map(String::as_str) == Some("]") {
                    expr.pop();
                }
                command_test(env, fs, &expr)
            }
            "source" | "." | "sh" | "bash" => command_source(self, env, fs, host, &args),
            other => {
                if let Some(path) = script_by_path(env, fs, other) {
                    #[cfg(feature = "source-plan")]
                    let begin = host.direct_start_us();
                    if let Ok(data) = fs.file_version(&path)
                        && let Some(result) = transport::path(env, fs, host, &path, data, &args, launch, stdin)
                    {
                        #[cfg(feature = "source-plan")]
                        if let Some(begin) = begin {
                            host.direct_finished(begin);
                        }
                        result
                    } else {
                        #[cfg(feature = "source-plan")]
                        host.direct_discarded();
                        command_source(self, env, fs, host, &[path])
                    }
                } else if let Some(result) = transport::run_delivered(env, fs, host, other, &args, false, stdin) {
                    result
                } else {
                    CommandResult::err(
                        &format!("unknown command: {other}"),
                        Some(String::from("unknown command")),
                    )
                }
            }
        };

        env.sync_pwd();
        result
    }
}

impl Default for ShellRuntime {
    fn default() -> Self {
        Self::new()
    }
}

struct CommandResult {
    stdout: Vec<u8>,
    status: u32,
    status_text: Option<String>,
    diagnostic: Option<String>,
    // Historical builtin errors use the display buffer. A nonzero exit
    // from an external command can still carry real stdout.
    builtin_error: bool,
    clear_screen: bool,
}

impl CommandResult {
    fn ok(stdout: String, status_text: Option<String>) -> Self {
        Self::bytes(stdout.into_bytes(), status_text)
    }

    fn bytes(stdout: Vec<u8>, status_text: Option<String>) -> Self {
        Self {
            stdout,
            status: 0,
            status_text,
            diagnostic: None,
            builtin_error: false,
            clear_screen: false,
        }
    }

    fn err(message: &str, status_text: Option<String>) -> Self {
        Self {
            stdout: message.as_bytes().to_vec(),
            status: 1,
            status_text,
            diagnostic: None,
            builtin_error: true,
            clear_screen: false,
        }
    }

    fn clear() -> Self {
        Self {
            stdout: Vec::new(),
            status: 0,
            status_text: Some(String::from("cleared")),
            diagnostic: None,
            builtin_error: false,
            clear_screen: true,
        }
    }
}

fn help_text(args: &[String]) -> CommandResult {
    // Preserve the full catalogue for serial consoles, pipes and redirection.
    let query = args.join(" ");
    let all = matches!(query.trim(), "" | "all");
    let filter = if all { "" } else { query.trim() };
    let mut next = None;
    let mut out = String::new();
    loop {
        let page = match crate::manual::page(filter, next, true, false) {
            Ok(page) => page,
            Err(error) => return CommandResult::err(error, None),
        };
        let _ = writeln!(&mut out, "[{}/{}]  {}", page.number, page.total, page.title);
        let width = page.rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
        for (usage, detail) in page.rows {
            let _ = writeln!(&mut out, "{usage:<width$}  {detail}");
        }
        if page.number >= page.total || !all && filter.bytes().all(|c| c.is_ascii_digit()) {
            break;
        }
        next = Some(page.number + 1);
    }
    out.pop();
    CommandResult::ok(out, Some(String::from("ok")))
}

fn command_table(env: &ShellEnvironment, fs: &mut MemoryVolume, args: &[String], stdin: &str) -> CommandResult {
    let usage = || CommandResult::err("table [-s delimiter] [file]", None);
    let (separator, files) = match args {
        [s, value, rest @ ..] if s == "-s" && value.chars().count() == 1 => (value.chars().next(), rest),
        [s, ..] if s == "-s" => return usage(),
        other => (None, other),
    };
    if files.len() > 1 { return usage(); }
    let input;
    let text = match files.first().map(String::as_str) {
        None | Some("-") => stdin,
        Some(path) => {
            let path = resolve_path(env.cwd(), path);
            let Ok(bytes) = fs.file_version(&path) else {
                return CommandResult::err("table: file unavailable", None);
            };
            input = bytes;
            let Ok(text) = core::str::from_utf8(&input) else {
                return CommandResult::err("table: expected UTF-8", None);
            };
            text
        }
    };
    match crate::table::align(text.lines(), separator) {
        Ok(lines) => CommandResult::ok(lines.join("\n"), None),
        Err(message) => CommandResult::err(message, None),
    }
}

fn command_cd(env: &mut ShellEnvironment, fs: &mut MemoryVolume, target: &str) -> CommandResult {
    let resolved = resolve_path(env.cwd(), target);
    match fs.list_path(&resolved) {
        Ok(_) => {
            env.set_cwd(resolved);
            CommandResult::ok(String::new(), Some(String::from("ok")))
        }
        Err(err) => CommandResult::err(
            &format!("cd: {:?}", err),
            Some(String::from("cd failed")),
        ),
    }
}

fn command_ls(env: &ShellEnvironment, fs: &mut MemoryVolume, target: &str) -> CommandResult {
    let path = resolve_path(env.cwd(), target);
    match fs.list_path(&path) {
        Ok(listing) => {
            if listing.entries.is_empty() {
                return CommandResult::ok(String::from("(empty)"), Some(String::from("ok")));
            }
            let mut out = String::new();
            for entry in listing.entries {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&entry.name);
                if entry.metadata.is_directory() {
                    out.push('/');
                }
            }
            CommandResult::ok(out, Some(String::from("ok")))
        }
        Err(err) => CommandResult::err(
            &format!("ls: {:?}", err),
            Some(String::from("ls failed")),
        ),
    }
}

/// Concatenate operands without decoding, adding separators or changing newlines.
fn command_cat(env: &ShellEnvironment, fs: &MemoryVolume, args: &[String], stdin: &[u8]) -> CommandResult {
    if args.is_empty() {
        return CommandResult::bytes(stdin.to_vec(), Some(String::from("ok")));
    }
    let mut out = Vec::new();
    for path in args {
        let version;
        let bytes = if path == "-" {
            stdin
        } else {
            version = match fs.file_version(&resolve_path(env.cwd(), path)) {
                Ok(data) => data,
                Err(err) => return CommandResult::err(
                    &format!("cat: {:?}: {:?}", path, err), Some(String::from("cat failed")),
                ),
            };
            version.as_slice()
        };
        if out.try_reserve(bytes.len()).is_err() {
            return CommandResult::err("cat: out of memory", Some(String::from("cat failed")));
        }
        out.extend_from_slice(bytes);
    }
    CommandResult::bytes(out, Some(String::from("ok")))
}

/// Creates missing files without truncating or reading existing contents.
fn command_touch(env: &ShellEnvironment, fs: &mut MemoryVolume, args: &[String]) -> CommandResult {
    if args.is_empty() {
        return CommandResult::err("touch: missing path", Some(String::from("touch failed")));
    }
    for path in args {
        let result = if path.is_empty() {
            Err(FsError::InvalidName)
        } else {
            touch_path(fs, &resolve_path(env.cwd(), path), path.ends_with('/'))
        };
        if let Err(err) = result {
            return CommandResult::err(
                &format!("touch: {:?}: {:?}", path, err),
                Some(String::from("touch failed")),
            );
        }
    }
    CommandResult::ok(String::new(), Some(String::from("ok")))
}

/// Opens a normalized path without truncation; existing directories are a
/// no-op because the memory volume has no timestamps. A trailing slash must
/// refer to an existing directory and never creates a regular file.
fn touch_path(fs: &mut MemoryVolume, path: &str, directory_only: bool) -> Result<(), FsError> {
    let mut parent = fs.root_directory()?.handle;
    if path == "/" {
        return Ok(());
    }
    let (ancestors, name) = path.rsplit_once('/').ok_or(FsError::InvalidName)?;
    for component in ancestors.split('/').filter(|s| !s.is_empty()) {
        parent = fs.open_directory(parent, component, DirectoryOpenOptions::default())?.handle;
    }
    if directory_only {
        fs.open_directory(parent, name, DirectoryOpenOptions::default())?;
        return Ok(());
    }
    match fs.open_file(parent, name, FileOpenOptions {
        write: true,
        create: true,
        truncate: false,
        ..FileOpenOptions::default()
    }) {
        Ok(_) | Err(FsError::IsDirectory) => Ok(()),
        Err(err) => Err(err),
    }
}

fn command_mkdir(env: &ShellEnvironment, fs: &mut MemoryVolume, args: &[String]) -> CommandResult {
    let (path, quiet) = match args {
        [p] if !p.is_empty() && !p.starts_with('-') => (p, false),
        [flag, p] if flag == "-p" && !p.is_empty() && !p.starts_with('-') => (p, true),
        _ => return CommandResult::err("usage: mkdir [-p] PATH", Some(String::from("mkdir failed"))),
    };
    let resolved = resolve_path(env.cwd(), path);
    let result = if quiet {
        links::mkdir(env, fs, path)
    } else {
        fs.create_dir_all(&resolved)
    };
    match result {
        Ok(()) if quiet => CommandResult::ok(String::new(), None),
        Ok(()) => CommandResult::ok(format!("created {resolved}"), Some(String::from("ok"))),
        Err(err) => CommandResult::err(
            &format!("mkdir: {:?}", err),
            Some(String::from("mkdir failed")),
        ),
    }
}

fn command_write(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    args: &[String],
    stdin: &[u8],
    append: bool,
) -> CommandResult {
    let Some(path) = args.first() else {
        let message = if append {
            "append: usage append <path> <text>"
        } else {
            "write: usage write <path> <text>"
        };
        let status = if append { "append failed" } else { "write failed" };
        return CommandResult::err(message, Some(String::from(status)));
    };

    let resolved = resolve_path(env.cwd(), path);
    let text = (args.len() > 1).then(|| args[1..].join(" "));
    let bytes = text.as_ref().map_or(stdin, |value| value.as_bytes());

    if append {
        return match fs.append_file_path(&resolved, bytes, false) {
            Ok(()) => CommandResult::ok(
                format!("appended {} bytes to {}", bytes.len(), resolved),
                Some(String::from("ok")),
            ),
            Err(err) => CommandResult::err(
                &format!("append: {:?}", err),
                Some(String::from("append failed")),
            ),
        };
    }

    match fs.replace_file_path(&resolved, bytes) {
        Ok(()) => CommandResult::ok(
            format!("wrote {} bytes to {}", bytes.len(), resolved),
            Some(String::from("ok")),
        ),
        Err(err) => CommandResult::err(
            &format!("write: {:?}", err),
            Some(String::from("write failed")),
        ),
    }
}

fn command_rm(env: &ShellEnvironment, fs: &mut MemoryVolume, args: &[String]) -> CommandResult {
    let (path, force, recursive) = match args {
        [p] if !p.is_empty() && !p.starts_with('-') => (p, false, false),
        [flag, p] if matches!(flag.as_str(), "-f" | "-rf" | "-fr")
            && !p.is_empty() && !p.starts_with('-') => (p, true, flag != "-f"),
        _ => return CommandResult::err("usage: rm [-f] PATH", Some(String::from("rm failed"))),
    };
    let resolved = resolve_path(env.cwd(), path);
    let result = if force {
        links::remove(env, fs, path, recursive)
    } else {
        fs.remove_path(&resolved)
    };
    match result {
        Ok(()) if force => CommandResult::ok(String::new(), None),
        Ok(()) => CommandResult::ok(format!("removed {resolved}"), Some(String::from("ok"))),
        Err(err) => CommandResult::err(
            &format!("rm: {:?}", err),
            Some(String::from("rm failed")),
        ),
    }
}

fn command_mv(env: &ShellEnvironment, fs: &mut MemoryVolume, args: &[String]) -> CommandResult {
    if args.len() != 2 {
        return CommandResult::err("mv: usage mv <old> <new>", Some(String::from("mv failed")));
    }
    let old_path = resolve_path(env.cwd(), &args[0]);
    let new_path = resolve_path(env.cwd(), &args[1]);
    match fs.rename_path(&old_path, &new_path) {
        Ok(()) => CommandResult::ok(
            format!("renamed {} -> {}", old_path, new_path),
            Some(String::from("ok")),
        ),
        Err(err) => CommandResult::err(
            &format!("mv: {:?}", err),
            Some(String::from("mv failed")),
        ),
    }
}

fn command_cp(env: &ShellEnvironment, fs: &mut MemoryVolume, args: &[String]) -> CommandResult {
    if args.len() != 2 {
        return CommandResult::err("cp: usage cp <src> <dst>", Some(String::from("cp failed")));
    }
    let src = resolve_path(env.cwd(), &args[0]);
    let dst = resolve_path(env.cwd(), &args[1]);
    match fs.read_file_path(&src) {
        Ok(bytes) => match fs.replace_file_path(&dst, &bytes) {
            Ok(()) => CommandResult::ok(
                format!("copied {} -> {}", src, dst),
                Some(String::from("ok")),
            ),
            Err(err) => CommandResult::err(
                &format!("cp: {:?}", err),
                Some(String::from("cp failed")),
            ),
        },
        Err(err) => CommandResult::err(
            &format!("cp: {:?}", err),
            Some(String::from("cp failed")),
        ),
    }
}

fn command_df(fs: &MemoryVolume) -> CommandResult {
    let stats = fs.volume_stats();
    CommandResult::ok(
        format!(
            "volume total={} free={} used={}%",
            stats.space.total_bytes(),
            stats.space.available_bytes(),
            stats.space.used_percent()
        ),
        Some(String::from("ok")),
    )
}

fn command_meminfo(env: &ShellEnvironment, fs: &MemoryVolume) -> CommandResult {
    let stats = fs.volume_stats();
    CommandResult::ok(
        format!(
            "{}\nresolution={} cpus={}\nfs blocks total={} free={} used={}%",
            env.system.memory,
            env.system.resolution,
            env.system.logical_cpus,
            stats.space.total_blocks,
            stats.space.free_blocks,
            stats.space.used_percent()
        ),
        Some(String::from("ok")),
    )
}

fn command_apps(fs: &mut MemoryVolume) -> CommandResult {
    let manifest = match fs.read_file_path("/system/manifest/apps.toml") {
        Ok(bytes) => String::from_utf8_lossy(&bytes).to_string(),
        Err(err) => {
            return CommandResult::err(
                &format!("apps: {:?}", err),
                Some(String::from("apps failed")),
            )
        }
    };
    let listing = match fs.list_path("/system/apps") {
        Ok(listing) => listing,
        Err(err) => {
            return CommandResult::err(
                &format!("apps: {:?}", err),
                Some(String::from("apps failed")),
            )
        }
    };

    let mut out = String::from("Installed built-in apps:\n");
    for entry in listing.entries {
        let _ = writeln!(&mut out, "- {}", entry.name);
    }
    out.push('\n');
    out.push_str(&manifest);
    CommandResult::ok(out, Some(String::from("ok")))
}

fn command_services(fs: &mut MemoryVolume) -> CommandResult {
    let manifest = match fs.read_file_path("/system/manifest/services.toml") {
        Ok(bytes) => String::from_utf8_lossy(&bytes).to_string(),
        Err(err) => {
            return CommandResult::err(
                &format!("services: {:?}", err),
                Some(String::from("services failed")),
            )
        }
    };
    let listing = match fs.list_path("/system/services") {
        Ok(listing) => listing,
        Err(err) => {
            return CommandResult::err(
                &format!("services: {:?}", err),
                Some(String::from("services failed")),
            )
        }
    };

    let mut out = String::from("Installed services:\n");
    for entry in listing.entries {
        let _ = writeln!(&mut out, "- {}", entry.name);
    }
    out.push('\n');
    out.push_str(&manifest);
    CommandResult::ok(out, Some(String::from("ok")))
}

fn command_launch(env: &mut ShellEnvironment, args: &[String]) -> CommandResult {
    let Some(id) = args.first() else {
        return CommandResult::err("launch: missing app id", Some(String::from("launch failed")));
    };
    if !builtin_apps().iter().any(|app| app.id == id) {
        return CommandResult::err(
            &format!("launch: unknown app id `{id}`"),
            Some(String::from("launch failed")),
        );
    }
    env.set_active_app(id.clone());
    CommandResult::ok(format!("active app -> {id}"), Some(String::from("ok")))
}

fn command_config_file(fs: &mut MemoryVolume, path: &str, label: &str) -> CommandResult {
    match fs.read_file_path(path) {
        Ok(bytes) => CommandResult::ok(
            format!("{label}:\n{}", String::from_utf8_lossy(&bytes)),
            Some(String::from("ok")),
        ),
        Err(err) => CommandResult::err(
            &format!("{label}: {:?}", err),
            Some(format!("{label} failed")),
        ),
    }
}

fn command_env(env: &ShellEnvironment) -> CommandResult {
    let mut out = String::new();
    for (name, value) in env.vars() {
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = write!(&mut out, "{name}={value}");
    }
    CommandResult::ok(out, Some(String::from("ok")))
}

fn command_export(env: &mut ShellEnvironment, args: &[String]) -> CommandResult {
    if args.is_empty() {
        return command_env(env);
    }

    for arg in args {
        match arg.split_once('=') {
            Some((name, value)) if is_identifier(name) => {
                env.vars.insert(name.to_string(), value.to_string());
            }
            _ => {
                return CommandResult::err(
                    "export: expected NAME=value",
                    Some(String::from("export failed")),
                );
            }
        }
    }
    CommandResult::ok(String::new(), Some(String::from("ok")))
}

fn command_grep(args: &[String], stdin: &str) -> CommandResult {
    let Some(needle) = args.first() else {
        return CommandResult::err("grep: missing pattern", Some(String::from("grep failed")));
    };
    let matches: Vec<&str> = stdin.lines().filter(|line| line.contains(needle)).collect();
    CommandResult::ok(matches.join("\n"), Some(String::from("ok")))
}

fn command_wc(stdin: &str) -> CommandResult {
    let lines = stdin.lines().count();
    let words = stdin.split_whitespace().count();
    let bytes = stdin.len();
    CommandResult::ok(format!("{lines} {words} {bytes}"), Some(String::from("ok")))
}

fn command_head(args: &[String], stdin: &str) -> CommandResult {
    let count = args
        .first()
        .and_then(|arg| arg.parse::<usize>().ok())
        .unwrap_or(10);
    let text = stdin.lines().take(count).collect::<Vec<_>>().join("\n");
    CommandResult::ok(text, Some(String::from("ok")))
}

fn command_tail(args: &[String], stdin: &str) -> CommandResult {
    let count = args
        .first()
        .and_then(|arg| arg.parse::<usize>().ok())
        .unwrap_or(10);
    let lines: Vec<&str> = stdin.lines().collect();
    let start = lines.len().saturating_sub(count);
    CommandResult::ok(lines[start..].join("\n"), Some(String::from("ok")))
}

fn command_source(
    runtime: &ShellRuntime,
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    args: &[String],
) -> CommandResult {
    if env.source_depth >= crate::interp::MAX_SCRIPT_DEPTH {
        return CommandResult::err("script: nesting too deep", None);
    }
    let Some(path) = args.first() else {
        return CommandResult::err("source: missing path", Some(String::from("source failed")));
    };
    let resolved = resolve_path(env.cwd(), path);
    match fs.read_file_path(&resolved) {
        Ok(bytes) => {
            let script = String::from_utf8_lossy(&bytes).to_string();
            let mut buffer = CapturedOutput {
                script: true,
                ..Default::default()
            };
            let depth = env.source_depth;
            env.source_depth += 1;
            let previous = env.vars.insert("0".into(), path.clone());
            let status = crate::interp::run_script(runtime, env, fs, &mut buffer, host, &script, depth);
            env.source_depth = depth;
            if let Some(previous) = previous {
                env.set_var("0", previous);
            } else {
                env.vars.remove("0");
            }
            CommandResult {
                stdout: buffer.text.into_bytes(),
                status,
                status_text: Some(if buffer.failed || status != 0 {
                    String::from("script failed")
                } else {
                    String::from("ok")
                }),
                diagnostic: buffer.diagnostic,
                builtin_error: false,
                clear_screen: buffer.clear,
            }
        }
        Err(err) => CommandResult::err(
            &format!("source: {:?}", err),
            Some(String::from("source failed")),
        ),
    }
}

/// `test` / `[ … ]` — the scripting condition primitive.
/// Supported: `-z s`, `-n s`, `a = b`, `a != b`, `-f p`, `-d p`,
/// `-eq -ne -lt -le -gt -ge` (integer), `! expr` (negation).
fn command_test(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    args: &[String],
) -> CommandResult {
    let ok = eval_test(env, fs, args);
    CommandResult {
        stdout: Vec::new(),
        status: if ok { 0 } else { 1 },
        status_text: Some(String::from(if ok { "true" } else { "false" })),
        diagnostic: None,
        builtin_error: false,
        clear_screen: false,
    }
}

/// Evaluates a `test` expression (host-testable core).
pub(crate) fn eval_test(env: &ShellEnvironment, fs: &mut MemoryVolume, args: &[String]) -> bool {
    if let Some((first, rest)) = args.split_first() {
        if first == "!" {
            return !eval_test(env, fs, rest);
        }
    }
    match args.len() {
        0 => false,
        1 => args[0] != "",
        2 => match args[0].as_str() {
            "-z" => args[1].is_empty(),
            "-n" => !args[1].is_empty(),
            flag => links::test(env, fs, flag, &args[1]),
        },
        3 => {
            let (lhs, op, rhs) = (&args[0], args[1].as_str(), &args[2]);
            match op {
                "=" | "==" => lhs == rhs,
                "!=" => lhs != rhs,
                "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge" => {
                    let (Some(a), Some(b)) = (lhs.parse::<i64>().ok(), rhs.parse::<i64>().ok())
                    else {
                        return false;
                    };
                    match op {
                        "-eq" => a == b,
                        "-ne" => a != b,
                        "-lt" => a < b,
                        "-le" => a <= b,
                        "-gt" => a > b,
                        _ => a >= b,
                    }
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// If `name` names an existing file (relative, `./x.sh` or absolute),
/// return the resolved path — scripts run like Linux `./script.sh`.
pub(crate) fn script_by_path(env: &ShellEnvironment, fs: &mut MemoryVolume, name: &str) -> Option<String> {
    if !name.starts_with("./") && !name.starts_with('/') && !name.starts_with("../") {
        return None;
    }
    let path = resolve_path(env.cwd(), name);
    fs.resolve_regular_file(&path).is_ok().then_some(path)
}

fn command_which(
    env: &ShellEnvironment, fs: &mut MemoryVolume, host: &dyn ShellHost, args: &[String],
) -> CommandResult {
    if args.is_empty() {
        return CommandResult::err("which: missing command name", Some(String::from("which failed")));
    }

    let mut out = Vec::new();
    let mut missing = false;
    for arg in args {
        if transport::profile(arg) {
            if let Some(location) = transport::installed(fs, host, arg) {
                out.push(location);
            } else {
                out.push(String::from("telegram: not installed (missing native boot profile)"));
                missing = true;
            }
            continue;
        }
        if builtin_command_names().contains(&arg.as_str()) {
            out.push(format!("{}: builtin", arg));
            continue;
        }

        if let Some(path) = transport::delivered(fs, arg) {
            out.push(path);
            continue;
        }
        let wrapper = format!("/usr/bin/{}", arg);
        if fs.resolve_regular_file(wrapper.as_str()).is_ok() {
            out.push(wrapper);
            continue;
        }

        let resolved = resolve_path(env.cwd(), arg);
        if fs.resolve_regular_file(resolved.as_str()).is_ok() {
            out.push(resolved);
            continue;
        }

        out.push(format!("{}: not found", arg));
        missing = true;
    }

    if missing {
        CommandResult::err(&out.join("\n"), Some(String::from("which failed")))
    } else {
        CommandResult::ok(out.join("\n"), Some(String::from("ok")))
    }
}

/// Returns the static names recognized by `which` and `type`.
///
/// Interactive front ends can query this without executing a command:
///
/// ```
/// assert!(orbita_shell::builtin_command_names().contains(&"pwd"));
/// ```
pub fn builtin_command_names() -> &'static [&'static str] {
    &[
        "id", "whoami", "lock", "su", "passwd", "account", "android", "java", "compat",
        "ui", "icon", "icons", "glass", "center", "developer", "sensors", "module",
        "help", "table", "clear", "pwd", "cd", "ls", "lsroot", "cat", "touch", "chmod", "mkdir", "write", "append",
        "ln", "readlink", "rm", "mv", "cp", "df", "echo", "history", "uname", "meminfo", "gpuinfo", "vmgpu", "apps",
        "services", "svcrun", "events", "desktop", "prefs", "launch", "toolchains", "netcfg", "ifconfig", "vpn", "ping",
        "pkg", "apt", "apt-get", "apk", "pacman", "dnf", "run", "bg", "jobs", "usb", "server", "fetch", "ps", "which", "type", "motd", "js", "ports", "cc", "telegram",
        "env", "set", "export", "true", "false", "grep", "wc", "head", "tail", "source", "sh",
        "bash", "test", "[", ".", ":", "command", "yad",
    ]
}

// ---------------------------------------------------------------------------
// Package manager (real): operates on the delivery directory `/pkg`
// (`.orbpkg` bundles staged by the host build) and the application
// namespace of the host; /apps remains a separate volatile staging area.
// ---------------------------------------------------------------------------

const PKG_DELIVERY_DIR: &str = "/pkg";
const PKG_APPS_DIR: &str = "/apps";

/// Strip `.orbpkg` / `.orbexec` suffixes from a file name.
fn package_stem(name: &str) -> String {
    let mut stem = name;
    for suffix in [".orbpkg", ".orbexec"] {
        if let Some(base) = stem.strip_suffix(suffix) {
            stem = base;
        }
    }
    stem.to_string()
}

/// Recognize only an isolated literal single-package install for cooperative
/// GUI execution. All shell syntax, including expansions, belongs to the interpreter.
pub fn interactive_install(line: &str) -> Option<PackageName<'_>> {
    if line.contains(['\n', '\r']) { return None; }
    let mut words = line.split_ascii_whitespace();
    let manager = words.next()?;
    let verb = words.next()?;
    if !matches!(manager, "pkg" | "apt" | "apt-get" | "apk" | "pacman" | "dnf")
        || !(matches!(verb, "install" | "add") || (manager == "pacman" && verb == "-S")) {
        return None;
    }
    let name = words.next()?;
    if words.next().is_some() { return None; }
    PackageName::parse(name.strip_suffix(".orbpkg").or_else(|| name.strip_suffix(".orbexec")).unwrap_or(name))
}

#[test]
fn only_plain_installs_leave_the_synchronous_interpreter() {
    for line in ["pkg install test.orbpkg", "pacman -S test", "apt-get install test", "apk add test"] {
        assert_eq!(interactive_install(line).unwrap().as_str(), "test");
    }
    for line in ["pkg install $x", "pkg install a;b", "pkg install a b", "pkg install a > b",
        "pkg install a && run a", "pkg install ../test", "pkg install a\ntrue", "pkg remove a"] {
        assert_eq!(interactive_install(line), None);
    }
}

fn command_package_manager(fs: &mut MemoryVolume, host: &mut dyn ShellHost, manager: &str, args: &[String], admin: bool) -> CommandResult {
    // Normalize the different front-end verbs onto one action set.
    let action = match (manager, args.first().map(String::as_str)) {
        (_, Some("install")) | (_, Some("add")) | ("pacman", Some("-S")) => "install",
        (_, Some("remove")) | (_, Some("uninstall")) | ("pacman", Some("-R")) => "remove",
        (_, Some("list")) | ("pacman", Some("-Q")) | (_, Some("ls")) => "list",
        (_, Some("info")) | (_, Some("status")) | (_, Some("show")) => "info",
        (_, Some("update")) | (_, Some("upgrade")) => "update",
        _ => {
            let usage = format!("{manager}: usage {manager} <list|install|remove|info|update> [name]");
            return CommandResult::err(&usage, Some(String::from("pkg usage")));
        }
    };
    if !admin && !matches!(action, "list" | "info") {
        return CommandResult::err("pkg: administrator required", None);
    }
    let rest: Vec<String> = args.iter().skip(1).cloned().collect();

    let manual = host.manual_packages();
    match action {
        "list" => {
            let mut lines = Vec::from([String::from("packages in /pkg (delivery):")]);
            match fs.list_path(PKG_DELIVERY_DIR) {
                Ok(listing) => {
                    if listing.entries.is_empty() {
                        lines.push(String::from("  (empty - stage .orbpkg bundles with `dm pkgbuild`)"));
                    }
                    for entry in listing.entries {
                        let installed = is_installed(fs, manual.as_deref(), &entry.name);
                        lines.push(format!("  {}{}", entry.name, if installed { " [installed]" } else { "" }));
                    }
                }
                Err(err) => {
                    lines.push(format!("  /pkg unavailable: {:?}", err));
                }
            }
            if let Some(names) = manual.as_ref() {
                lines.push(String::from("persistent manual apps:"));
                lines.extend(names.iter().map(|name| format!("  {name}")));
            }
            lines.push(String::from("volatile apps in /apps:"));
            if let Ok(listing) = fs.list_path(PKG_APPS_DIR) {
                for entry in listing.entries {
                    lines.push(format!("  {}", entry.name));
                }
            }
            CommandResult::ok(lines.join("\n"), Some(String::from("ok")))
        }
        "install" => {
            if rest.is_empty() {
                return CommandResult::err(
                    "pkg install: missing package name",
                    Some(String::from("pkg failed")),
                );
            }
            let mut lines = Vec::new();
            let mut failed = false;
            for name in &rest {
                match pkg_install_one(fs, host, manual.is_some(), name) {
                    Ok(message) => lines.push(message),
                    Err(message) => {
                        failed = true;
                        lines.push(message);
                    }
                }
            }
            let output = lines.join("\n");
            if failed {
                CommandResult::err(&output, Some(String::from("pkg failed")))
            } else {
                CommandResult::ok(output, Some(String::from("ok")))
            }
        }
        "remove" => {
            if rest.is_empty() {
                return CommandResult::err(
                    "pkg remove: missing package name",
                    Some(String::from("pkg failed")),
                );
            }
            let mut lines = Vec::new();
            let mut failed = false;
            for name in &rest {
                match pkg_remove_one(fs, host, manual.is_some(), name) {
                    Ok(message) => lines.push(message),
                    Err(message) => {
                        failed = true;
                        lines.push(message);
                    }
                }
            }
            let output = lines.join("\n");
            if failed {
                CommandResult::err(&output, Some(String::from("pkg failed")))
            } else {
                CommandResult::ok(output, Some(String::from("ok")))
            }
        }
        "info" => {
            let Some(name) = rest.first() else {
                return CommandResult::err("pkg info: missing name", Some(String::from("pkg failed")));
            };
            let stem = package_stem(name);
            let bundle = format!("{PKG_DELIVERY_DIR}/{stem}.orbpkg");
            match fs.read_file_path(&bundle) {
                Ok(bytes) => {
                    let mut lines = vec![format!("{stem}: bundle {} bytes", bytes.len())];
                    if let Some(line) = manifest_lookup_line(&bytes, "version") {
                        lines.push(format!("version={}", line));
                    }
                    if let Some(line) = manifest_lookup_line(&bytes, "description") {
                        lines.push(format!("description={}", line));
                    }
                    lines.push(format!("installed={}", is_installed(fs, manual.as_deref(), stem.as_str())));
                    CommandResult::ok(lines.join("\n"), Some(String::from("ok")))
                }
                Err(_) => CommandResult::err(
                    &format!("pkg info: `{stem}` not found in /pkg"),
                    Some(String::from("pkg failed")),
                ),
            }
        }
        _ => {
            // update: delivery dir is rebuilt by the host; nothing to refresh here.
            CommandResult::ok(
                String::from("package delivery /pkg is rebuilt on every host build (dm build)"),
                Some(String::from("ok")),
            )
        }
    }
}

/// Extract a `key=value` manifest line from an `.orbpkg` bundle.
fn manifest_lookup_line(bytes: &[u8], key: &str) -> Option<String> {
    let text = core::str::from_utf8(bytes).ok()?;
    for line in text.lines() {
        if let Some((name, value)) = line.split_once('=') {
            if name.trim() == key {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

fn is_installed(fs: &mut MemoryVolume, manual: Option<&[String]>, bundle_name: &str) -> bool {
    let stem = package_stem(bundle_name);
    manual.is_some_and(|names| names.contains(&stem))
        || fs.list_path(PKG_APPS_DIR).is_ok_and(|listing| {
            let image = format!("{stem}.orbexec");
            listing.entries.iter().any(|entry| entry.name == image && !entry.metadata.is_directory())
        })
}

/// Install to the managed disk store when available, or stage only in RAM
/// for an explicitly volatile host (including Live USB).
fn pkg_install_one(fs: &mut MemoryVolume, host: &mut dyn ShellHost, persistent: bool, name: &str) -> Result<String, String> {
    let stem = package_stem(name);
    let key = PackageName::parse(&stem).ok_or_else(|| format!("pkg install: invalid package name `{stem}`"))?;
    let bundle = format!("{PKG_DELIVERY_DIR}/{stem}.orbpkg");
    let bytes = fs.file_version(&bundle)
        .map_err(|err| format!("pkg install: `{stem}` not in /pkg ({err:?})"))?;

    if persistent {
        host.install_manual_version(key, bytes).map_err(|err| format!("pkg install: `{stem}`: {err}"))?;
        return Ok(format!("pkg: installed `{stem}` (persistent)"));
    }
    fs.create_dir_all(PKG_APPS_DIR)
        .map_err(|err| format!("pkg install: prepare {PKG_APPS_DIR} failed ({err:?})"))?;
    let target = format!("{PKG_APPS_DIR}/{stem}.orbexec");
    fs.install_version(&target, bytes)
        .map_err(|err| format!("pkg install: write {target} failed ({err:?})"))?;
    Ok(format!("pkg: installed `{stem}` -> {target} (volatile)"))
}

fn pkg_remove_one(fs: &mut MemoryVolume, host: &mut dyn ShellHost, persistent: bool, name: &str) -> Result<String, String> {
    let stem = package_stem(name);
    let key = PackageName::parse(&stem).ok_or_else(|| format!("pkg remove: invalid package name `{stem}`"))?;
    if persistent {
        return match host.remove_manual(key).map_err(|err| format!("pkg remove: `{stem}`: {err}"))? {
            ManualRemoval::Absent => Err(format!("pkg remove: `{stem}` not installed manually")),
            ManualRemoval::Removed => Ok(format!("pkg: removed `{stem}`")),
            ManualRemoval::ReclaimDeferred => Ok(format!("pkg: removed `{stem}` (sector reclaim deferred)")),
        };
    }
    let target = format!("{PKG_APPS_DIR}/{stem}.orbexec");
    fs.remove_path(&target).map_err(|err| format!("pkg remove: `{stem}` not installed ({err:?})"))?;
    Ok(format!("pkg: removed `{stem}`"))
}

// ---------------------------------------------------------------------------
// Native applications (`run`, `ps`) and live networking (`ping`, `netcfg`).
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Launch {
    Foreground,
    Background,
    // One literal, interactive command. Never inherited by a script.
    DesktopFile,
    DesktopFolder,
}

fn command_run(
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    args: &[String],
    mode: Launch,
    stdin: Option<Arc<Vec<u8>>>,
) -> CommandResult {
    let background = mode == Launch::Background;
    let Some(name) = args.first() else {
        return CommandResult::err("run: usage run <app> [args]", Some(String::from("run failed")));
    };
    if name == "--folder" {
        if mode != Launch::DesktopFolder || stdin.is_some() {
            return CommandResult::err(folder::USAGE, None);
        }
        return folder::run(env, fs, host, &args[1..]);
    }
    // A graphical launch never falls back to the manual package of the
    // same name or passes arguments to the registered Telegram profile.
    if name == "--window" || name == "--window-home" {
        if !background || stdin.is_some() {
            return CommandResult::err("use bg --window NAME or bg --window-home DIR NAME without stdin", None);
        }
        let (folder, argv) = if name == "--window-home" {
            let Some((path, rest)) = args[1..].split_first() else {
                return CommandResult::err("bg --window-home /home/user/DIR NAME [ARGS]", None);
            };
            (Some(path.as_str()), rest)
        } else {
            (None, &args[1..])
        };
        return transport::window(env, fs, host, argv, folder);
    }
    // A grant can target only the pinned desktop. Resolve it before
    // manual packages, path aliases and old /apps entries of the same name.
    if name == "telegram" && args[1..].iter().any(|a| a == "--tcp") {
        return transport::launch(env, fs, host, name, &args[1..], background);
    }
    let stem = package_stem(name);
    // Explicit paths keep their original direct-file behavior. Canonical
    // package names resolve to the managed image before transient staging.
    let direct = resolve_path(env.cwd(), name);
    if let Some(key) = PackageName::parse(&stem) {
        match host.exec_manual(fs, key, env, &args[1..]) {
            Ok(Some(execution)) => return run_result(background, &stem, Ok(execution)),
            Ok(None) => {}
            Err(message) => return run_result(background, &stem, Err(message)),
        }
    }
    let desktop = transport::profile(name);
    let explicit = name.contains('/') || name.ends_with(".orbimg")
        || name.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("exe"));
    if (explicit || !desktop)
        && let Ok(data) = fs.file_version(&direct)
        && (explicit || data.starts_with(b"ORBIMG") || data.starts_with(b"\x7fELF"))
        && let Some(result) = transport::path(env, fs, host, &direct, data, &args[1..], mode, stdin.clone())
    {
        return result;
    }
    // Keep explicit file paths and manually installed packages literal. Old
    // desktop shortcuts launch a full workspace, even on upgraded volumes
    // that still contain the previous demonstration bundles.
    let legacy = match name.as_str() {
        "files" => Some(("explorer", None)),
        "settings" => Some(("preferences", None)),
        "monitor" => Some(("preferences", Some("display"))),
        "about" => Some(("preferences", Some("about"))),
        _ => None,
    };
    if let Some((package, page)) = legacy {
        let mut launch = Vec::from([String::from(package)]);
        launch.extend(page.map(String::from));
        launch.extend(args[1..].iter().cloned());
        return command_run(env, fs, host, &launch, mode, stdin);
    }
    let candidates = [
        direct,
        format!("{PKG_APPS_DIR}/{stem}.orbexec"),
        format!("{PKG_APPS_DIR}/{stem}.orbpkg"),
        format!("/bin/{}.orbexec", stem),
    ];
    // A profile name must never pick up a file from the current directory.
    // Managed or staged native packages still take precedence over a desktop profile.
    for candidate in candidates.iter().skip(usize::from(desktop)) {
        if fs.resolve_regular_file(candidate).is_ok() {
            return run_result(background, &stem, host.exec_app(env, fs, candidate, &args[1..]));
        }
    }
    if desktop {
        return transport::launch(env, fs, host, name, &args[1..], background);
    }
    if let Some(result) = transport::run_delivered(env, fs, host, name, &args[1..], background, stdin) {
        return result;
    }
    CommandResult::err(
        &format!("run: application `{stem}` not found (pkg install it first)"),
        Some(String::from("run failed")),
    )
}

fn run_result(background: bool, stem: &str, result: Result<(i32, String), String>) -> CommandResult {
    match result {
        Ok((0, message)) if background => CommandResult::ok(message, None),
        Ok((code, mut stdout)) => {
            if !stdout.is_empty() {
                stdout.push('\n');
            }
            stdout.push_str(&format!("{stem} exited with code {code}"));
            CommandResult {
                stdout: stdout.into_bytes(), status: code.unsigned_abs(), status_text: Some(String::from("ok")),
                diagnostic: None,
                builtin_error: false,
                clear_screen: false,
            }
        }
        Err(message) => CommandResult::err(&message, Some(String::from("run failed"))),
    }
}

fn command_ps(host: &mut dyn ShellHost) -> CommandResult {
    let rows = host.process_rows();
    let mut lines = Vec::from([String::from("PID  NAME                 STATE")]);
    if rows.is_empty() {
        lines.push(String::from("(no processes)"));
    }
    for (pid, name, state) in rows {
        lines.push(format!("{:<4} {:<20} {}", pid, name, state));
    }
    CommandResult::ok(lines.join("\n"), Some(String::from("ok")))
}

fn command_fetch(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    args: &[String],
) -> CommandResult {
    let action = match args {
        [cmd, url] if cmd == "start" && !url.is_empty() => FetchCommand::Start(url),
        [cmd, url] if cmd == "measure" && !url.is_empty() => FetchCommand::Measure(url),
        [cmd, path] if cmd == "save" && !path.is_empty() => FetchCommand::Save(resolve_path(env.cwd(), path)),
        [] => FetchCommand::Poll,
        [cmd] if cmd == "poll" => FetchCommand::Poll,
        [cmd] if cmd == "cancel" => FetchCommand::Cancel,
        _ => return CommandResult::err("fetch: usage fetch start <url> | measure <url> | poll | save <new-file> | cancel", None),
    };
    match host.fetch(fs, action) {
        Ok(line) => CommandResult::ok(line, None),
        Err(error) => CommandResult::err(&format!("fetch: {error}"), None),
    }
}

fn command_server(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    args: &[String],
) -> CommandResult {
    if !env.can_administer() && !(args.is_empty() || matches!(args, [s] if s == "status")) {
        return CommandResult::err("server: administrator required", None);
    }
    let action = match args {
        [] => ServerCommand::Status,
        [cmd] if cmd == "status" => ServerCommand::Status,
        [cmd] if cmd == "stop" => ServerCommand::Stop,
        [cmd, path] if cmd == "publish" && !path.is_empty() => {
            ServerCommand::Publish(resolve_path(env.cwd(), path))
        }
        [cmd, rest @ ..] if cmd == "start" => {
            let lan = rest.last().is_some_and(|s| s == "lan");
            let port = match &rest[..rest.len() - usize::from(lan)] {
                [] => Some(8080),
                [n] if n.bytes().all(|c| c.is_ascii_digit()) => n.parse::<u16>().ok(),
                _ => None,
            };
            let Some(port @ 1..) = port else {
                return CommandResult::err("server: expected start [1-65535] [lan]", None);
            };
            ServerCommand::Start { port, lan }
        }
        _ => return CommandResult::err(
            "server: usage server start [port] [lan] | publish <file> | status | stop", None,
        ),
    };
    match host.server(fs, action) {
        Ok(line) => CommandResult::ok(line, None),
        Err(error) => CommandResult::err(&format!("server: {error}"), None),
    }
}

fn command_ping(host: &mut dyn ShellHost, args: &[String]) -> CommandResult {
    let [target] = args else {
        return CommandResult::err("ping: usage ping <ip>", Some(String::from("ping failed")));
    };
    match host.ping(target) {
        Ok(line) => CommandResult::ok(line, Some(String::from("ok"))),
        Err(line) => CommandResult::err(&line, Some(String::from("ping failed"))),
    }
}

fn command_netcfg(fs: &mut MemoryVolume, host: &dyn ShellHost) -> CommandResult {
    let mut out = String::new();
    let live = host.network_status();
    for path in ["/etc/network.toml", "/run/network/status.toml"] {
        if path.starts_with("/run/") && live.is_some() { continue; }
        if let Ok(bytes) = fs.read_file_path(path) {
            let _ = writeln!(&mut out, "{}:", path);
            let _ = writeln!(&mut out, "{}", String::from_utf8_lossy(&bytes));
        }
    }
    if let Some(status) = live { out.push_str(&status); }
    if out.is_empty() {
        out.push_str("netcfg: no network configuration files");
    }
    CommandResult::ok(out, Some(String::from("ok")))
}


#[derive(Default)]
struct CapturedOutput {
    // Command substitutions and test consoles join display rows. A script
    // feeds a byte stream into a pipe or file, including the final newline.
    script: bool,
    text: String,
    clear: bool,
    failed: bool,
    diagnostic: Option<String>,
}

impl ShellOutput for CapturedOutput {
    fn write_line(&mut self, line: &str) {
        if !self.script && !self.text.is_empty() {
            self.text.push('\n');
        }
        self.text.push_str(line);
        if self.script {
            self.text.push('\n');
        }
    }

    fn write_stream(&mut self, text: &str) {
        if self.script {
            self.text.push_str(text);
        } else {
            emit_text(self, text);
        }
    }

    fn diagnostic(&mut self, message: &str) {
        // Keep only one bounded diagnostic for a script. Substitution
        // text and all pipeline input remain completely independent.
        self.diagnostic = Some(message.into());
    }

    fn set_status(&mut self, status: &str) {
        self.failed = status.contains("failed") || status.contains("error") || status == "false";
    }

    fn clear(&mut self) {
        self.clear = true;
        self.text.clear();
    }
}

fn has_stdout_redirect(command: &SimpleCommand) -> bool {
    command.stdout_to_stderr || command
        .redirects
        .iter()
        .any(|redirect| matches!(redirect.kind, RedirectKind::Output | RedirectKind::Append))
}

fn apply_redirections(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    command: &SimpleCommand,
    stdout: &[u8],
) -> Result<(), String> {
    for redirect in &command.redirects {
        let path = resolve_path(env.cwd(), &expand_argument(env, &redirect.target));
        if path == "/dev/null" {
            continue;
        }
        match redirect.kind {
            RedirectKind::Input => {}
            RedirectKind::Output => {
                fs.replace_file_path(&path, stdout)
                    .map_err(|err| format!("redirect > {:?}: {:?}", path, err))?;
            }
            RedirectKind::Append => {
                fs.append_file_path(&path, stdout, true)
                    .map_err(|err| format!("redirect >> {:?}: {:?}", path, err))?;
            }
        }
    }
    Ok(())
}

fn read_stdin(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    command: &SimpleCommand,
    mut input: Option<Arc<Vec<u8>>>,
) -> Result<Option<Arc<Vec<u8>>>, String> {
    for redirect in &command.redirects {
        if redirect.kind == RedirectKind::Input {
            let path = resolve_path(env.cwd(), &expand_argument(env, &redirect.target));
            let bytes = fs
                .file_version(&path)
                .map_err(|err| format!("redirect < {:?}: {:?}", path, err))?;
            input = Some(bytes);
        }
    }
    Ok(input)
}

fn emit_text<O: ShellOutput>(output: &mut O, text: &str) {
    if text.is_empty() {
        return;
    }
    for line in text.lines() {
        output.write_line(line);
    }
}

pub(crate) fn expand_argument(env: &ShellEnvironment, arg: &CommandArg) -> String {
    expand_argument_from(env, env.vars(), arg)
}

fn expand_argument_from(
    env: &ShellEnvironment,
    vars: &BTreeMap<String, String>,
    arg: &CommandArg,
) -> String {
    if !arg.expand {
        return arg.word.clone();
    }

    let chars: Vec<char> = arg.word.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;

    while index < chars.len() {
        if chars[index] != '$' {
            out.push(chars[index]);
            index += 1;
            continue;
        }

        // Arithmetic expansion: $(( expr )) — nesting-aware scan.
        if index + 2 < chars.len() && chars[index + 1] == '(' && chars[index + 2] == '(' {
            if let Some(end) = find_arith_end(&chars, index + 3) {
                let expr: String = chars[index + 3..end].iter().collect();
                let vars = vars.clone();
                let value = crate::arith::eval(&expr, |name| {
                    resolve_var(env, &vars, name).trim().parse::<i64>().ok()
                });
                match value {
                    Some(number) => out.push_str(&number.to_string()),
                    // Division by zero / syntax error: keep the text as-is
                    // so the failure is visible in the output.
                    None => out.push_str(&chars[index..end + 2].iter().collect::<String>()),
                }
                // `end` points at the first `)` of the closing pair: skip
                // exactly the two parens.
                index = end + 2;
                continue;
            }
        }

        if index + 1 < chars.len() && chars[index + 1] == '{' {
            let mut end = index + 2;
            while end < chars.len() && chars[end] != '}' {
                end += 1;
            }
            if end < chars.len() {
                let name: String = chars[index + 2..end].iter().collect();
                out.push_str(resolve_var(env, vars, &name).as_str());
                index = end + 1;
                continue;
            }
        }

        // Single-character special parameters: `$?`, `$#`.
        if index + 1 < chars.len() && (chars[index + 1] == '?' || chars[index + 1] == '#') {
            let name: String = chars[index + 1..index + 2].iter().collect();
            out.push_str(resolve_var(env, vars, &name).as_str());
            index += 2;
            continue;
        }
        let mut end = index + 1;
        while end < chars.len()
            && (chars[end] == '_' || chars[end].is_ascii_alphanumeric())
        {
            end += 1;
        }
        if end == index + 1 {
            out.push('$');
            index += 1;
            continue;
        }
        let name: String = chars[index + 1..end].iter().collect();
        out.push_str(resolve_var(env, vars, &name).as_str());
        index = end;
    }

    out
}

fn resolve_var(env: &ShellEnvironment, vars: &BTreeMap<String, String>, name: &str) -> String {
    if name == "?" {
        return env.last_status.to_string();
    }
    vars.get(name).cloned().unwrap_or_default()
}

/// Finds the `))` closing a `$((` opened before `start` (paren-nesting
/// aware). Returns the index of the first `)` of the closing pair.
fn find_arith_end(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut index = start;
    while index < chars.len() {
        match chars[index] {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    // The first `)` of the closing `))`.
                    return if index + 1 < chars.len() && chars[index + 1] == ')' {
                        Some(index)
                    } else {
                        None
                    };
                }
                depth -= 1;
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// Command-substitution depth bound (`$( $( $( … ) ) )` chains).
const MAX_SUBST_DEPTH: u32 = 4;

/// Expands one argument: `$(cmd)` substitutions run the command and splice
/// its (newline-trimmed) stdout, then `$VAR` / `$(( ))` expand as usual.
fn expand_arg_with_substitution(
    runtime: &ShellRuntime,
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    arg: &CommandArg,
    scoped: &BTreeMap<String, String>,
    depth: u32,
) -> String {
    if !arg.expand || !arg.word.contains("$(") || arg.word.contains("$((") {
        // No plain substitution; `$(( ))`-only words still need arithmetic.
        return expand_argument_from(env, scoped, arg);
    }
    if depth >= MAX_SUBST_DEPTH {
        return format!("substitution too deep: {}", arg.word);
    }

    let chars: Vec<char> = arg.word.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] != '$' {
            out.push(chars[index]);
            index += 1;
            continue;
        }
        // Skip arithmetic: handled by expand_argument_from afterwards.
        if index + 2 < chars.len() && chars[index + 1] == '(' && chars[index + 2] == '(' {
            out.push('$');
            index += 1;
            continue;
        }
        if index + 1 >= chars.len() || chars[index + 1] != '(' {
            out.push(chars[index]);
            index += 1;
            continue;
        }
        // Find the balanced `)` for this `$(`.
        let Some(end) = (|| {
            let mut depth_paren = 1i32;
            let mut at = index + 2;
            while at < chars.len() {
                match chars[at] {
                    '(' => depth_paren += 1,
                    ')' => {
                        depth_paren -= 1;
                        if depth_paren == 0 {
                            return Some(at);
                        }
                    }
                    _ => {}
                }
                at += 1;
            }
            None
        })() else {
            out.push(chars[index]);
            index += 1;
            continue;
        };
        let inner: String = chars[index + 2..end].iter().collect();
        let mut captured = CapturedOutput::default();
        if let Ok(script) = runtime.parser.parse_batch(&inner) {
            runtime.execute_substituted(
                env, fs, &mut captured, host, &script, depth + 1, Launch::Foreground, false,
            );
            let text = captured.text.trim_end_matches('\n');
            // Multi-line output collapses to spaces (sh semantics).
            out.push_str(&text.replace('\n', " "));
        } else {
            out.push_str(&inner);
        }
        index = end + 1;
    }

    // Remaining `$VAR` / `$(( ))` in the spliced text.
    expand_argument_from(env, scoped, &CommandArg::new(out, arg.quoted, true))
}

// Only standalone literal invocations may enter a background worker.
// Expansions, chaining and complex redirects retain the shell's ordering.
fn literal_arguments(line: &str, name: &str) -> Option<Vec<String>> {
    let (args, output) = literal_output(line, name)?;
    output.is_none().then_some(args)
}

fn literal_output(line: &str, name: &str) -> Option<(Vec<String>, Option<String>)> {
    if !line.strip_prefix(name).is_some_and(|s| s.starts_with(' ')) || line.contains(['$', '`']) {
        return None;
    }
    let script = ShellParser::new().parse_script(line).ok()?;
    let [pipeline] = script.pipelines.as_slice() else {
        return None;
    };
    let [command] = pipeline.commands.as_slice() else {
        return None;
    };
    if command.name.as_ref()?.word != name || !command.assignments.is_empty() {
        return None;
    }
    let output = match command.redirects.as_slice() {
        [] => None,
        [item] if item.kind == RedirectKind::Output => Some(item.target.word.clone()),
        _ => return None,
    };
    Some((command.args.iter().map(|s| s.word.clone()).collect(), output))
}

fn resolve_path(cwd: &str, input: &str) -> String {
    if input.is_empty() || input == "." {
        return String::from(cwd);
    }
    if input.starts_with('/') {
        return normalize_path(input);
    }
    if cwd == "/" {
        normalize_path(&format!("/{input}"))
    } else {
        normalize_path(&format!("{cwd}/{input}"))
    }
}

fn normalize_path(path: &str) -> String {
    let mut stack: Vec<&str> = Vec::new();
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                let _ = stack.pop();
            }
            other => stack.push(other),
        }
    }
    if stack.is_empty() {
        String::from("/")
    } else {
        let mut normalized = String::from("/");
        for (index, part) in stack.iter().enumerate() {
            if index > 0 {
                normalized.push('/');
            }
            normalized.push_str(part);
        }
        normalized
    }
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first == '_' || first.is_ascii_alphabetic()) {
        return false;
    }
    chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}


#[cfg(test)]
mod file_command_tests {
    use super::*;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

    /// Executes file commands through the actual parser, pipeline and VFS.
    fn run(fs: &mut MemoryVolume, line: &str) -> (u32, String) {
        run_with_host(fs, &mut NoopShellHost, line)
    }

    fn run_with_host(fs: &mut MemoryVolume, host: &mut dyn ShellHost, line: &str) -> (u32, String) {
        let runtime = ShellRuntime::new();
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "test", "1M", "80x25", 1));
        env.set_cwd("/work");
        let mut out = CapturedOutput::default();
        runtime.execute_line(&mut env, fs, &mut out, host, line);
        (env.last_status(), out.text)
    }

    /// Returns a temporary RAM volume with one directory for relative operands.
    pub(super) fn volume() -> MemoryVolume {
        let block_size = BlockSize(4096);
        let mut fs = MemoryVolume::new(VolumeId(1), block_size, 1024, FsCapabilities { block_size, features: &[] });
        fs.create_dir_all("/work").unwrap();
        fs
    }

    #[test]
    fn write_and_append_keep_non_text_stdin_until_overridden_by_an_argument() {
        let mut fs = volume();
        fs.replace_file_path("/work/b", b"\0\xffA").unwrap();
        for line in ["cat b | write x", "append x < b", "cat b | append x tail", "cat b >> x"] {
            assert_eq!(run(&mut fs, line).0, 0, "{line}");
        }
        assert_eq!(fs.read_file_path("/work/x").unwrap(), b"\0\xffA\0\xffAtail\0\xffA");
    }

    #[test]
    fn only_a_matching_hex_dump_enables_the_next_program() {
        let mut fs = volume();
        for (dump, matched) in [("00ff4180001782", true), ("00ff4180001783", false), ("ff4180001782", false)] {
            fs.replace_file_path("/work/hex", format!("{dump}\n").as_bytes()).unwrap();
            let (code, text) = run(&mut fs, "cat hex; test $(cat hex) = 00ff4180001782 && echo success");
            assert_eq!(text.contains("success"), matched, "{text}");
            assert_eq!(code == 0, matched, "{text}");
        }
    }

    #[test]
    fn manual_and_table_survive_the_actual_shell_and_file_pipeline() {
        let mut fs = volume();
        assert!(run(&mut fs, "help 2").1.contains("Files and folders"));
        assert!(run(&mut fs, "help fetch").1.contains("fetch save FILE"));
        assert!(run(&mut fs, "help | grep android").1.contains("android list"));
        assert!(run(&mut fs, "help ? сервер").1.contains("server start"));
        assert_eq!(run(&mut fs, "help 99999").0, 1);
        fs.create_file_path("/work/n", "Год\tШт\n2026\t4\n1999\t23\n".as_bytes()).unwrap();
        let direct = run(&mut fs, "table n");
        assert_eq!(direct, run(&mut fs, "cat n | table"));
        assert!(direct.1.contains("2026   4"));
        assert!(run(&mut fs, "echo a,b | table -s ,").1.contains("a  b"));
        assert_eq!(run(&mut fs, "table -s").0, 1);
        assert_eq!(run(&mut fs, "table ../missing").0, 1);
    }

    #[test]
    fn script_redirection_keeps_line_breaks_and_passes_through_file_bytes() {
        let mut fs = volume();
        fs.replace_file_path("/work/plain", b"bytes").unwrap();
        fs.replace_file_path("/work/dos", b"one\r\ntwo\r\n").unwrap();
        fs.replace_file_path("/work/lines.sh", b"echo first\necho\necho last\n").unwrap();
        fs.replace_file_path("/work/wrap.sh", b"sh lines.sh\ncat dos\ncat plain\n").unwrap();
        assert_eq!(run(&mut fs, "sh wrap.sh > out").0, 0);
        assert_eq!(fs.read_file_path("/work/out").unwrap(), b"first\n\nlast\none\r\ntwo\r\nbytes");
        assert_eq!(run(&mut fs, "sh lines.sh | cat > out").0, 0);
        assert_eq!(run(&mut fs, "sh lines.sh >> out").0, 0);
        assert_eq!(fs.read_file_path("/work/out").unwrap(), b"first\n\nlast\nfirst\n\nlast\n");
        fs.replace_file_path("/work/empty.sh", b"true\n").unwrap();
        assert_eq!(run(&mut fs, "sh empty.sh > out").0, 0);
        assert!(fs.read_file_path("/work/out").unwrap().is_empty());
    }

    #[test]
    fn script_can_select_stock_then_reactivate_an_existing_design() {
        let mut fs = volume();
        let mut design = crate::design::Design::new("calculator").unwrap();
        design.install(&mut fs, "layout", "style").unwrap();
        assert_eq!(run(&mut fs, "ui edit calculator").0, 0);
        let path = "/home/user/ui/apps/calculator/style.css";
        fs.replace_file_path(path, b"custom").unwrap();
        design.install(&mut fs, "layout", "updated").unwrap();
        assert_eq!(design.refresh(&fs, |_,c| c == "custom"), Some(true));
        assert_eq!(run(&mut fs, "ui reset calculator").0, 0);
        assert_eq!(design.refresh(&fs, |_,c| c == "updated"), Some(true));
        assert_eq!(run(&mut fs, "ui edit calculator").0, 0);
        assert_eq!(design.refresh(&fs, |_,c| c == "custom"), Some(true));
        assert!(run(&mut fs, "ui path calculator").1.contains("/system/ui/apps/calculator"));
        assert_ne!(run(&mut fs, "ui edit ../etc").0, 0);
    }

    #[derive(Default)]
    struct ManualTestHost {
        #[cfg(feature = "source-desktop-disk")]
        mounted: bool,
        telegram: bool,
        images: BTreeMap<String, Vec<u8>>,
        fail: bool,
        background: bool,
        console: bool,
        launched: Option<Arc<Vec<u8>>>,
        console_write: Option<&'static str>,
        bundle_write: Option<&'static str>,
    }

    #[cfg(feature = "source-plan")]
    #[test]
    fn only_explicit_home_source_path_routes_to_the_reader_without_retokenizing() {
        let mut fs = volume();
        let raw = include_bytes!("../../orbita-compat/tests/examples/hello.elf");
        fs.create_dir_all("/home/user").unwrap();
        fs.create_dir_all("/pkg").unwrap();
        for name in ["/home/user/program", "/home/user/renamed.orbimg", "/pkg/renamed.orbimg", "/work/program"] {
            fs.create_file_path(name, raw).unwrap();
        }
        let mut host = ManualTestHost::default();
        for line in ["/home/user/renamed.orbimg", "bg /home/user/program", "/pkg/renamed.orbimg",
                     "run renamed", "/work/program"] {
            assert_ne!(run_with_host(&mut fs, &mut host, line).0, 0, "{line}");
            assert!(host.launched.is_none());
        }
        let source = fs.file_version("/home/user/program").unwrap();
        let (status, _) = run_with_host(&mut fs, &mut host, "/home/user/program 'two words' > out");
        assert_eq!(status, 23);
        assert!(Arc::ptr_eq(host.launched.as_ref().unwrap(), &source));
        assert_eq!(fs.read_file_path("/work/out").unwrap(), b"two words");
        assert_eq!(host.images.get("measured").unwrap(), &1234u64.to_le_bytes());
        host.images.remove("measured");
        assert_eq!(run_with_host(&mut fs, &mut host, "echo done").0, 0);
        assert!(!host.images.contains_key("measured"));
    }

    #[cfg(feature = "source-window")]
    #[test]
    fn source_windows_are_explicit_pinned_home_files_without_folder_grants() {
        let mut fs = volume();
        let raw = include_bytes!("../../orbita-compat/tests/examples/hello.elf");
        fs.create_dir_all("/home/user").unwrap();
        fs.create_dir_all("/pkg").unwrap();
        for name in ["/home/user/client", "/home/user/fake.orbimg", "/pkg/client.orbimg", "/work/client"] {
            fs.create_file_path(name, raw).unwrap();
        }
        fs.create_symlink_path("/home/user/jump", "/home/user/client").unwrap();
        let mut host = ManualTestHost::default();
        for line in [
            "bg --window /home/user/fake.orbimg", "bg --window client", "bg --window ./client",
            "bg --window /home/user/jump", "bg --window /home/user/../user/client",
            "bg --window-home /home/user /home/user/client", "run --window /home/user/client",
            "bg --window /home/user/client < client",
        ] {
            assert_ne!(run_with_host(&mut fs, &mut host, line).0, 0, "{line}");
            assert!(host.launched.is_none() && !host.background);
        }
        let version = fs.file_version("/home/user/client").unwrap();
        let (status, message) = run_with_host(
            &mut fs, &mut host, "bg --window /home/user/client 'two words' --tcp",
        );
        assert_eq!((status, message.as_str()), (0, "private display"));
        assert!(Arc::ptr_eq(host.launched.as_ref().unwrap(), &version));
        assert!(!host.background);
    }

    #[cfg(feature = "source-window")]
    #[test]
    fn raw_window_gets_only_a_literal_selected_directory_and_no_extra_argument() {
        let mut fs = volume();
        fs.create_dir_all("/home/user/app data").unwrap();
        let raw = include_bytes!("../../orbita-compat/tests/examples/hello.elf");
        fs.create_file_path("/home/user/client", raw).unwrap();
        fs.create_file_path("/home/user/app data/selected", b"ok").unwrap();
        fs.create_file_path("/home/user/outside", b"private").unwrap();
        fs.create_symlink_path("/home/user/alias", "/home/user/app data").unwrap();
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        let mut host = ManualTestHost::default();
        for path in [
            "/home/user", "/home/user/", "/home/user/alias", "/home/user/app data/..",
            "/home/user/./app data", "/home/user/outside", "/home/user/missing", "app data",
        ] {
            let command = format!("bg --window-home '{path}' /home/user/client");
            assert_ne!(run_with_host(&mut fs, &mut host, &command).0, 0, "{path}");
            assert!(host.launched.is_none() && !host.background);
        }
        let original = fs.file_version("/home/user/client").unwrap();
        let command = "bg --window-home '/home/user/app data' /home/user/client 'one argument'";
        assert_eq!(run_with_host(&mut fs, &mut host, command), (0, "selected directory".into()));
        assert!(Arc::ptr_eq(host.launched.as_ref().unwrap(), &original));
        assert!(!host.background);
    }

    #[cfg(feature = "source-desktop")]
    #[test]
    fn mounted_window_needs_a_literal_path_and_never_runs_a_registered_profile() {
        struct Media;
        impl orbita_fs::FileSource for Media {
            fn load(&self) -> Result<Arc<Vec<u8>>, orbita_fs::FsError> {
                Ok(Arc::new(alloc::vec![0x41; 1 << 20]))
            }
        }
        let mut fs = volume();
        fs.create_dir_all("/programs").unwrap();
        fs.create_dir_all("/home/user").unwrap();
        let path = "/programs/Telegram";
        fs.install_source(path, 1 << 20, Arc::new(Media)).unwrap();
        fs.set_owner_path(path, 0, 0).unwrap();
        fs.set_permissions_path(path, orbita_fs::InodePermissions(0o555)).unwrap();
        let mut host = ManualTestHost::default();
        for line in ["bg --window Telegram", "bg --window telegram",
                     "bg --window /programs/../programs/Telegram", "bg --window /programs/./Telegram",
                     "bg --window /programs//Telegram", "bg --window-home /home/user /programs/Telegram"] {
            assert_ne!(run_with_host(&mut fs, &mut host, line).0, 0, "{line}");
            assert!(host.launched.is_none());
        }
        let (code, message) = run_with_host(&mut fs, &mut host, "bg --window /programs/Telegram");
        assert_eq!((code, message.as_str()), (0, "mounted file"));
        assert!(Arc::ptr_eq(host.launched.as_ref().unwrap(), &fs.file_version(path).unwrap()));
        assert!(!host.background);
    }

    #[cfg(feature = "source-desktop-disk")]
    #[test]
    fn mounted_range_uses_the_exact_checked_handle_without_reading_or_falling_back() {
        struct Ranges;
        impl orbita_fs::FileSource for Ranges {
            fn load(&self) -> Result<Arc<Vec<u8>>, orbita_fs::FsError> {
                panic!("the shell must not read the program")
            }
            fn range_len(&self) -> Option<usize> { Some(2 << 20) }
            fn read_at(&self, _: usize, _: &mut [u8]) -> Result<usize, orbita_fs::FsError> {
                panic!("only the authorized host may read the ranges")
            }
        }
        let mut fs = volume();
        fs.create_dir_all("/programs").unwrap();
        fs.create_dir_all("/home/user").unwrap();
        let path = "/programs/viewer";
        fs.install_source(path, 2 << 20, Arc::new(Ranges)).unwrap();
        fs.set_owner_path(path, 0, 0).unwrap();
        let line = "bg --window /programs/viewer 'one argument'";
        let mut host = ManualTestHost::default();
        for mode in [0o444, 0o755] {
            fs.set_permissions_path(path, orbita_fs::InodePermissions(mode)).unwrap();
            assert_ne!(run_with_host(&mut fs, &mut host, line).0, 0);
            assert!(!host.mounted && !host.background);
        }
        fs.set_permissions_path(path, orbita_fs::InodePermissions(0o555)).unwrap();
        let (code, message) = run_with_host(&mut fs, &mut host, line);
        assert_eq!((code, message.as_str()), (0, "range source"));
        assert!(host.mounted && host.launched.is_none() && !host.background);
    }

    impl ShellHost for ManualTestHost {
        #[cfg(feature = "source-desktop-disk")]
        fn start_mounted_window(
            &mut self, _: &ShellEnvironment, fs: &mut MemoryVolume, path: &str,
            source: Arc<dyn orbita_fs::FileSource>, args: &[String], folder: Option<orbita_fs::DesktopGrant>,
        ) -> Result<(i32, String), String> {
            assert!(self.background && !self.mounted && folder.is_none());
            assert_eq!(path, "/programs/viewer");
            assert_eq!(args, ["one argument"]);
            let exact = orbita_compat::native::image::source::desktop_source(fs, 1000, path).unwrap();
            assert!(Arc::ptr_eq(&source, &exact));
            self.mounted = true;
            Ok((0, "range source".into()))
        }

        #[cfg(feature = "source-window")]
        fn start_source_window(
            &mut self, _: &ShellEnvironment, fs: &mut MemoryVolume,
            path: &str, version: Arc<Vec<u8>>, args: &[String], folder: Option<orbita_fs::DesktopGrant>,
        ) -> Result<(i32, String), String> {
            assert!(self.background);
            #[cfg(feature = "source-desktop")]
            if path == "/programs/Telegram" {
                assert!(args.is_empty() && folder.is_none());
                self.launched = Some(version);
                return Ok((0, "mounted file".into()));
            }
            assert_eq!(path, "/home/user/client");
            if let Some(folder) = folder {
                let files = folder.bind(fs).unwrap();
                let read = orbita_fs::AccessRequest { read: true, write: false, execute: false };
                assert!(files.lookup("/home/user/selected", read).is_ok());
                assert!(files.lookup("/home/user/outside", read).is_err());
                assert!(files.lookup("/home/user/client", read).is_err());
                assert_eq!(args, ["one argument"]);
                assert!(self.launched.replace(version).is_none());
                return Ok((0, "selected directory".into()));
            }
            assert_eq!(args, ["two words", "--tcp"]);
            assert!(self.launched.replace(version).is_none());
            Ok((0, "private display".into()))
        }

        #[cfg(feature = "source-plan")]
        fn direct_start_us(&self) -> Option<u64> { Some(1234) }

        #[cfg(feature = "source-plan")]
        fn direct_finished(&mut self, begin: u64) {
            if self.launched.is_some() {
                self.images.insert("measured".into(), begin.to_le_bytes().to_vec());
            }
        }

        #[cfg(feature = "source-plan")]
        fn exec_source(
            &mut self, _: &ShellEnvironment, _: &mut MemoryVolume, path: &str,
            source: Arc<Vec<u8>>, args: &[String], _: Option<Arc<Vec<u8>>>,
        ) -> Result<ConsoleOutput, String> {
            assert_eq!(path, "/home/user/program");
            assert_eq!(args, ["two words"]);
            assert!(self.launched.replace(source).is_none());
            Ok(ConsoleOutput { status: 23, stdout: args[0].as_bytes().to_vec(), stderr: Vec::new() })
        }
        fn preference(&mut self, key: &str, value: Option<&str>) -> Result<String, &'static str> {
            if key != "previews" { return Err("unknown preference"); }
            if let Some(v) = value {
                if !matches!(v, "hide" | "show") { return Err("unknown value"); }
                self.images.insert("preview-value".into(), v.as_bytes().to_vec());
            }
            Ok(String::from_utf8_lossy(self.images.get("preview-value").map_or(&b"show"[..], Vec::as_slice)).into_owned())
        }
        fn background(&mut self, enabled: bool) -> bool {
            self.background = enabled;
            true
        }
        fn exec_reviewed(&mut self, task: &orbita_compat::Task)
            -> Option<Result<orbita_compat::Output, orbita_compat::Error>>
        {
            if !self.console { return None; }
            task.native_image()?.ok()?;
            if self.fail { return Some(Err(orbita_compat::Error::Address)); }
            Some(Ok(orbita_compat::Output::plain(task.arguments().join("|"), String::new(), 91, 0)))
        }
        fn exec_console(
            &mut self, env: &ShellEnvironment, fs: &mut MemoryVolume, path: &str,
            image: orbita_compat::native::image::ConsoleImage<'_>, args: &[String],
            stdin: Option<Arc<Vec<u8>>>,
        ) -> Option<Result<ConsoleOutput, String>> {
            if !self.console { return None; }
            let program = image.program();
            let version = image.version();
            assert_eq!(orbita_compat::native::Program::parse(&version).unwrap().entry(), program.entry());
            assert!(!self.background);
            self.launched = Some(version);
            if self.fail { return Some(Err("run: private memory unavailable".into())); }
            if let Some(name) = self.console_write {
                fs.replace_file_path(&resolve_path(env.cwd(), name), path.as_bytes()).unwrap();
            }
            let status = if program.platform() == orbita_compat::Platform::Linux { 23 } else { 27 };
            let stdout = stdin.map_or_else(|| format!("{path}|{}", args.join("|")).into_bytes(), |v| v.as_ref().clone());
            Some(Ok(ConsoleOutput { status, stdout, stderr: b"diagnostic".to_vec() }))
        }
        fn exec_javascript(&mut self, expression: bool, input: Arc<Vec<u8>>)
            -> Result<ConsoleOutput, String>
        {
            assert!(!self.background);
            if self.fail { return Err("unavailable".into()); }
            let size = u32::from_le_bytes(input[..4].try_into().unwrap()) as usize;
            if &input[4 + size..] == b"bad()" {
                return Ok(ConsoleOutput {
                    status: 1,
                    stdout: Vec::new(),
                    stderr: b"\nTypeError: bad\x1b()\nignored detail".to_vec(),
                });
            }
            self.images.insert("lib".into(), input[4..4+size].to_vec());
            self.images.insert("code".into(), input[4+size..].to_vec());
            let stdout = if expression { b"expression\n".to_vec() } else { b"script\n".to_vec() };
            Ok(ConsoleOutput { status: 0, stdout, stderr: Vec::new() })
        }
        fn exec_bundle(
            &mut self, env: &ShellEnvironment, fs: &mut MemoryVolume, path: &str,
            version: Arc<Vec<u8>>, args: &[String], stdin: Option<Arc<Vec<u8>>>,
        ) -> Result<ConsoleOutput, String> {
            assert!(self.console && !self.background);
            let dir = orbita_abi::image::command::Directory::read(&version).unwrap();
            assert_eq!(dir.program.name, "sample");
            self.launched = Some(version);
            if self.fail { return Err("denied command".into()); }
            if let Some(name) = self.bundle_write {
                fs.replace_file_path(&resolve_path(env.cwd(), name), path.as_bytes())
                    .map_err(|_| String::from("cannot write to shell volume"))?;
            }
            let stdout = stdin.map_or_else(|| format!("{path}|{}", args.join("|")).into_bytes(), |v| v.as_ref().clone());
            Ok(ConsoleOutput { status: 27, stdout, stderr: b"warning only\n".to_vec() })
        }
        fn start_window(
            &mut self, _: &ShellEnvironment, _: &MemoryVolume, version: Arc<Vec<u8>>,
            args: &[String], folder: Option<orbita_fs::DesktopGrant>,
        ) -> Result<(i32, String), String> {
            assert!(self.background);
            let dir = orbita_abi::image::command::Directory::read(&version).unwrap();
            if self.fail { return Err("denied window".into()); }
            let label = if folder.is_some() { "selected" } else { "window" };
            Ok((0, format!("{label}|{}|{}", dir.program.name, args.join("|"))))
        }
        fn telegram_registered(&self, fs: &MemoryVolume) -> bool {
            self.telegram && matches!(fs.stat_path_nofollow("/pkg/telegram.ready"), Err(orbita_fs::FsError::NotFound))
        }
        fn start_telegram(&mut self, _: &ShellEnvironment, _: &mut MemoryVolume, tcp: bool)
            -> Result<(i32, String), String>
        {
            assert!(self.background);
            Ok((0, format!("pinned|telegram|tcp={tcp}")))
        }
        fn start_telegram_in(
            &mut self, _: &ShellEnvironment, fs: &mut MemoryVolume, grant: orbita_fs::DesktopGrant,
        ) -> Result<(i32, String), String> {
            assert!(self.background);
            let home = grant.bind(fs).unwrap();
            let probe = orbita_fs::AccessRequest { read: true, write: false, execute: false };
            assert!(home.lookup("/home/user/selected", probe).is_ok());
            assert!(home.lookup("/home/user/outside", probe).is_err());
            Ok((0, "pinned|telegram|folder".into()))
        }
        fn exec_app(&mut self, _: &mut ShellEnvironment, fs: &mut MemoryVolume, path: &str, args: &[String])
            -> Result<(i32, String), String>
        {
            if matches!(path, "/apps/preferences.orbpkg" | "/apps/explorer.orbpkg") {
                return Ok((0, format!("{}:{}", path, args.join("|"))));
            }
            if matches!(path, "/apps/browser.orbpkg" | "/apps/cc.orbpkg" | "/apps/elf.orbpkg") { return Ok((0, args.join("|"))); }
            Ok((0, String::from_utf8_lossy(&fs.read_file_path(path).unwrap()).into_owned()))
        }
        fn process_rows(&mut self) -> Vec<(u32, String, String)> { Vec::new() }
        fn fetch(&mut self, _: &mut MemoryVolume, command: FetchCommand<'_>) -> Result<String, String> {
            Ok(format!("{command:?}"))
        }
        fn vpn(&mut self, _: &MemoryVolume, command: VpnCommand<'_>) -> Result<String, String> {
            match command {
                VpnCommand::Ready => Err("offline".into()),
                _ => Ok(format!("{command:?}")),
            }
        }
        fn server(&mut self, _: &mut MemoryVolume, command: ServerCommand) -> Result<String, String> {
            Ok(format!("{command:?}"))
        }
        fn network_status(&self) -> Option<String> {
            Some(String::from("eth-virtio-net 10.71.0.15/24 up"))
        }
        fn ping(&mut self, target: &str) -> Result<String, String> {
            if target == "10.71.0.2" { Ok(String::from("reply")) }
            else { Err(String::from("request timed out")) }
        }
        fn manual_packages(&mut self) -> Option<Vec<String>> {
            Some(self.images.keys().cloned().collect())
        }
        fn install_manual(&mut self, name: PackageName<'_>, bytes: &[u8]) -> Result<(), String> {
            if self.fail { return Err(String::from("test storage error")); }
            self.images.insert(String::from(name.as_str()), bytes.to_vec());
            Ok(())
        }
        fn remove_manual(&mut self, name: PackageName<'_>) -> Result<ManualRemoval, String> {
            Ok(if self.images.remove(name.as_str()).is_some() { ManualRemoval::Removed } else { ManualRemoval::Absent })
        }
        fn exec_manual(&mut self, _: &mut MemoryVolume, name: PackageName<'_>, _: &ShellEnvironment, _: &[String]) -> Result<Option<(i32, String)>, String> {
            if self.fail { return Err(String::from("test storage error")); }
            Ok(self.images.get(name.as_str()).map(|bytes| (0, String::from_utf8_lossy(bytes).into_owned())))
        }
    }

    #[test]
    fn download_urls_do_not_enter_the_shared_shell_history() {
        let runtime = ShellRuntime::new();
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "test", "1M", "80x25", 1));
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        for line in [
            "fetch start https://example.org/a?query=private",
            " fetch   measure https://example.org/private",
            "speedtest https://example.org/private",
            "download https://example.org/private example",
            "fetch poll",
            "fetch cancel",
        ] {
            runtime.execute_line(&mut env, &mut fs, &mut CapturedOutput::default(), &mut host, line);
        }
        assert_eq!(env.history(), ["fetch poll", "fetch cancel"]);
    }

    #[test]
    fn fetch_has_no_public_ticket_argument_and_saves_relative_to_cwd() {
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        let mut command = |s| run_with_host(&mut fs, &mut host, s);
        assert!(command("fetch start http://localhost:8080/").1.contains("http://localhost:8080/"));
        assert!(command("fetch measure http://localhost:8080/").1.contains("Measure("));
        assert!(command("fetch poll").1.contains("Poll"));
        assert!(command("fetch save 'index 1.html'").1.contains("/work/index 1.html"));
        assert!(command("fetch cancel").1.contains("Cancel"));
        for line in ["fetch measure", "fetch measure x y", "fetch poll 1", "fetch cancel 2", "fetch save", "fetch start", "fetch save 3 file"] {
            assert_ne!(command(line).0, 0, "{line}");
        }
    }

    #[test]
    fn server_uses_explicit_bind_and_resolves_file_in_this_shell() {
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        let mut command = |s| run_with_host(&mut fs, &mut host, s);
        assert!(command("server start").1.contains("port: 8080, lan: false"));
        assert!(command("server start 8010 lan").1.contains("port: 8010, lan: true"));
        assert!(command("server publish 'a b.html'").1.contains("/work/a b.html"));
        assert!(command("server").1.contains("Status"));
        assert!(command("server stop").1.contains("Stop"));
        for line in ["server start 0", "server start 65536", "server start -1", "server start 88 xyz",
            "server start lan 88", "server publish", "server status 3", "server stop now"] {
            assert_ne!(command(line).0, 0, "{line}");
        }
        assert_ne!(run(&mut fs, "server start").0, 0);
    }

    #[test]
    fn vpn_status_and_profile_names_round_trip_in_scripts() {
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        for (line, expected) in [
            ("vpn", "Status"), ("vpn list", "List"),
            (r#"vpn show "Local lab.conf""#, r#"Show("Local lab.conf")"#),
            ("vpn up office.conf", r#"Up("office.conf")"#),
            ("vpn ready || vpn down", "Down"),
        ] {
            let (rc, text) = run_with_host(&mut fs, &mut host, line);
            assert_eq!(rc, 0, "{line}: {text}");
            assert!(text.contains(expected), "{line}: {text}");
        }
        assert_ne!(run(&mut fs, "vpn list").0, 0);
        for line in ["vpn ready", "vpn show", "vpn down now", "vpn up ../a.conf",
            "vpn up /tmp/a.conf", "vpn up .hidden.conf", "vpn up a.conf b.conf", "vpn up a"] {
            assert_ne!(run_with_host(&mut fs, &mut host, line).0, 0, "{line}");
        }
    }

    #[test]
    fn vpn_commands_require_real_administrator_identity() {
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "test", "1M", "80x25", 1));
        env.enter_account("guest", 1001, false, "");
        env.set_var("USER", "root");
        for line in ["vpn", "vpn list", "vpn up office.conf", "vpn down"] {
            let mut out = CapturedOutput::default();
            ShellRuntime::new().execute_line(&mut env, &mut fs, &mut out, &mut host, line);
            assert_ne!(env.last_status(), 0);
            assert!(out.text.contains("administrator required"));
        }
    }

    #[test]
    fn network_commands_report_current_state_and_real_ping_status() {
        let mut fs = volume();
        fs.create_dir_all("/run/network").unwrap();
        fs.create_file_path("/run/network/status.toml", b"stale").unwrap();
        let mut host = ManualTestHost::default();
        for command in ["ifconfig", "netcfg"] {
            let (code, value) = run_with_host(&mut fs, &mut host, command);
            assert_eq!(code, 0);
            assert!(value.contains("eth-virtio-net 10.71.0.15/24 up"));
            assert!(!value.contains("stale"));
        }
        assert!(run(&mut fs, "netcfg").1.contains("stale"));
        assert_ne!(run(&mut fs, "ifconfig").0, 0);
        assert_ne!(run_with_host(&mut fs, &mut host, "ifconfig eth0 down").0, 0);
        assert_ne!(run_with_host(&mut fs, &mut host, "ping 10.71.0.5").0, 0);
        assert_ne!(run_with_host(&mut fs, &mut host, "ping 10.71.0.2 extra").0, 0);
        assert_eq!(run_with_host(&mut fs, &mut host, "ping 10.71.0.2").0, 0);
    }

    #[test]
    fn background_requires_a_pump_and_does_not_report_a_fake_exit() {
        let (code, _) = run_with_host(&mut volume(), &mut NoopShellHost, "bg hello");
        assert_ne!(code, 0);
        let result = run_result(true, "hello", Ok((0, String::from("started"))));
        assert_eq!(result.stdout, b"started");
        assert_eq!(run_with_host(&mut volume(), &mut NoopShellHost, "jobs").0, 0);
        assert_ne!(run_with_host(&mut volume(), &mut NoopShellHost, "usb sync").0, 0);
        assert_ne!(run_with_host(&mut volume(), &mut NoopShellHost, "usb eject").0, 0);
        assert!(run_with_host(&mut volume(), &mut NoopShellHost, "usb status").1.contains("Live"));
        assert!(run_with_host(&mut volume(), &mut NoopShellHost, "usb sync all").1.contains("status|sync"));
    }

    #[test]
    fn old_desktop_shortcuts_use_real_workspaces_and_leave_explicit_bundles_alone() {
        let mut host = ManualTestHost::default();
        let mut fs = volume();
        fs.create_dir_all("/apps").unwrap();
        for name in ["preferences", "explorer", "monitor"] {
            fs.create_file_path(&format!("/apps/{name}.orbpkg"), b"old demo").unwrap();
        }
        for (cmd, expected) in [
            ("bg settings network", "/apps/preferences.orbpkg:network"),
            ("bg monitor", "/apps/preferences.orbpkg:display"),
            ("bg about", "/apps/preferences.orbpkg:about"),
            ("bg files '/home/My notes'", "/apps/explorer.orbpkg:/home/My notes"),
            ("bg /apps/monitor.orbpkg", "old demo"),
        ] {
            let (code, output) = run_with_host(&mut fs, &mut host, cmd);
            assert_eq!((code, output.trim()), (0, expected), "{cmd}");
            assert!(!host.background);
        }
        host.images.insert(String::from("monitor"), b"installed by user".to_vec());
        assert_eq!(run_with_host(&mut fs, &mut host, "bg monitor").1.trim(), "installed by user");
    }

    #[test]
    fn desktop_preferences_work_in_scripts_and_propagate_exit_status() {
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        fs.create_file_path("/work/prefs.sh", b"v=hide\nprefs previews $v > log && prefs previews\n").unwrap();
        let (status, out) = run_with_host(&mut fs, &mut host, "sh prefs.sh");
        assert_eq!(status, 0, "{out}");
        assert_eq!(out.trim(), "hide");
        assert_eq!(fs.read_file_path("/work/log").unwrap(), b"hide");
        for bad in ["prefs", "prefs other", "prefs previews a b", "prefs previews 'show; echo bad'"] {
            assert_ne!(run_with_host(&mut fs, &mut host, bad).0, 0);
        }
        assert_eq!(run_with_host(&mut fs, &mut host, "prefs previews").1.trim(), "hide");
        assert_ne!(run(&mut fs, "prefs previews").0, 0);
    }

    pub(super) fn sample_directory() -> Vec<u8> {
        use orbita_abi::image::command::{LINKER, MAGIC};
        let mut bytes = Vec::from(MAGIC);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        for (name, kind) in [("sample", 3u8), (LINKER, 3), ("libc.so.6", 4)] {
            bytes.extend_from_slice(&(name.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&64u32.to_le_bytes());
            bytes.extend_from_slice(name.as_bytes());
            bytes.extend_from_slice(b"ORBIMG");
            bytes.extend_from_slice(&[kind, 1]);
            bytes.extend_from_slice(&[0; 56]);
        }
        let size = bytes.len() as u32;
        bytes[8..12].copy_from_slice(&size.to_le_bytes());
        bytes
    }

    #[test]
    fn short_commands_use_one_cold_read_and_launch_the_checked_version() {
        use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

        struct Source {
            bytes: Vec<u8>,
            reads: AtomicUsize,
        }
        impl orbita_fs::FileSource for Source {
            fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
                self.reads.fetch_add(1, Relaxed);
                Ok(Arc::new(self.bytes.clone()))
            }
        }

        for (bytes, status) in [
            (sample_directory(), 27),
            (include_bytes!("../../../assets/test-kit/hello.orbimg").to_vec(), 23),
        ] {
            let mut fs = volume();
            let mut host = ManualTestHost { console: true, ..ManualTestHost::default() };
            let source = Arc::new(Source { bytes, reads: AtomicUsize::new(0) });
            let pkg = "/pkg/sample.orbimg";
            fs.create_dir_all("/pkg").unwrap();
            for path in [pkg, "/work/local"] {
                fs.install_source(path, source.bytes.len(), source.clone()).unwrap();
            }
            fs.create_symlink_path("/pkg/alias.orbimg", pkg).unwrap();
            for call in ["alias", "run alias", "which alias"] {
                assert_eq!(run_with_host(&mut fs, &mut host, call).0, 1, "{call}");
            }
            assert_eq!(source.reads.load(Relaxed), 0);
            assert_eq!(run_with_host(&mut fs, &mut host, "which sample"), (0, String::from(pkg)));
            assert_eq!(source.reads.swap(0, Relaxed), 1);
            assert_eq!(run_with_host(&mut fs, &mut host, "bg sample").0, 1);
            assert_eq!(source.reads.swap(0, Relaxed), 1);
            assert!(host.launched.is_none() && !host.background);

            let input = b"\0a\xffb\n";
            fs.create_file_path("/work/binary", input).unwrap();
            for (call, path) in [("sample", pkg), ("run sample", pkg), ("run local", "/work/local")] {
                let line = format!("{call} < binary > out");
                assert_eq!(run_with_host(&mut fs, &mut host, &line).0, status, "{line}");
                assert_eq!(fs.read_file_path("/work/out").unwrap(), input);
                let launched = host.launched.take().unwrap();
                assert!(Arc::ptr_eq(&launched, &fs.file_version(path).unwrap()), "{line}");
                assert_eq!(source.reads.swap(0, Relaxed), 1, "{line}");
                let weak = Arc::downgrade(&launched);
                drop(launched);
                assert!(weak.upgrade().is_none(), "{line}");
            }
            // The next command must inspect its own version, even if the
            // replacement has the right magic and the same delivery name.
            fs.replace_file_path(pkg, &source.bytes[..source.bytes.len() - 1]).unwrap();
            for call in ["sample", "run sample", "type sample"] {
                assert_eq!(run_with_host(&mut fs, &mut host, call).0, 1, "{call}");
                assert!(host.launched.is_none());
            }
        }
    }

    #[test]
    fn foreground_bundles_write_to_the_live_volume_from_the_current_directory() {
        let mut fs = volume();
        let bytes = sample_directory();
        fs.create_dir_all("/pkg").unwrap();
        fs.create_dir_all("/work/sub").unwrap();
        fs.create_file_path("/pkg/sample.orbimg", &bytes).unwrap();
        fs.create_file_path("/work/sub/local.orbimg", &bytes).unwrap();
        let mut host = ManualTestHost { console: true, ..ManualTestHost::default() };
        for (line, output, path) in [
            ("sample", "by-name", "/pkg/sample.orbimg"),
            ("run sample", "by-run", "/pkg/sample.orbimg"),
            ("./local.orbimg", "explicit", "/work/sub/local.orbimg"),
            ("run ./local.orbimg", "explicit-run", "/work/sub/local.orbimg"),
        ] {
            host.bundle_write = Some(output);
            let command = format!("cd sub && {line}");
            assert_eq!(run_with_host(&mut fs, &mut host, &command).0, 27, "{line}");
            assert_eq!(fs.read_file_path(&format!("/work/sub/{output}")).unwrap(), path.as_bytes());
            assert!(fs.read_file_path(&format!("/work/{output}")).is_err());
            assert!(Arc::ptr_eq(&host.launched.take().unwrap(), &fs.file_version(path).unwrap()));
        }

        host.bundle_write = Some("blocked");
        for (line, status) in [
            ("bg sample", 1),
            ("bg ./local.orbimg", 1),
            ("bg --window sample", 0),
            ("bg --window ./local.orbimg", 0),
        ] {
            let command = format!("cd sub && {line}");
            assert_eq!(run_with_host(&mut fs, &mut host, &command).0, status, "{line}");
            assert!(host.launched.is_none());
            assert!(fs.read_file_path("/work/sub/blocked").is_err());
        }
    }

    #[test]
    fn only_a_literal_selected_folder_grants_a_background_window_any_files() {
        let mut fs = volume();
        fs.create_dir_all("/pkg").unwrap();
        fs.create_dir_all("/home/user/app data").unwrap();
        fs.create_file_path("/home/user/plain", b"text").unwrap();
        fs.create_symlink_path("/home/user/link", "/home/user/app data").unwrap();
        fs.create_file_path("/pkg/sample.orbimg", &sample_directory()).unwrap();
        let mut host = ManualTestHost::default();
        for line in [
            "bg --window-home '/home/user/app data' sample arg",
            "bg --window-home /home/user /pkg/sample.orbimg arg",
        ] {
            assert_eq!(run_with_host(&mut fs, &mut host, line).1, "selected|sample|arg");
            assert!(!host.background);
        }
        let ordinary = "bg --window sample --window-home /home/user";
        assert_eq!(run_with_host(&mut fs, &mut host, ordinary).1,
            "window|sample|--window-home|/home/user");
        for line in [
            "bg --window-home", "bg --window-home /home/user",
            "run --window-home /home/user sample", "bg --window-home /home/user sample < /home/user/plain",
            "bg --window-home /home/user telegram", "bg --window-home /home/user/link sample",
            "bg --window-home /home/user/plain sample", "bg --window-home /home/user/missing sample",
            "bg --window-home /home/user/../user sample", "bg --window-home /pkg sample",
            "bg --window-home . sample", "bg --window-home /home/user --tcp",
        ] {
            let (code, text) = run_with_host(&mut fs, &mut host, line);
            assert_ne!(code, 0, "{line} {text}");
            assert!(!text.contains("selected|") && !text.contains("window|") && !host.background);
        }
        assert!(!fs.try_exists("/home/user/missing").unwrap());
    }

    #[test]
    fn window_only_accepts_named_or_explicit_v5_files_without_inheriting_grants() {
        let bytes = sample_directory();
        let mut fs = volume();
        fs.create_dir_all("/pkg").unwrap();
        fs.create_file_path("/pkg/sample.orbimg", &bytes).unwrap();
        fs.create_file_path("/pkg/other.orbimg", &bytes).unwrap();
        fs.create_file_path("/pkg/telegram.ready", b"fixture").unwrap();
        fs.create_file_path("/work/local.orbimg", &bytes).unwrap();
        fs.create_file_path("/work/damaged", &bytes[..bytes.len()-1]).unwrap();
        fs.create_symlink_path("/work/jump", "/pkg/sample.orbimg").unwrap();
        fs.create_file_path("/work/win.exe",
            include_bytes!("../../orbita-compat/tests/examples/hello.exe")).unwrap();
        let mut host = ManualTestHost::default();
        host.images.insert("sample".into(), b"manual".to_vec());
        for cmd in ["bg --window sample 'a b' --tcp", "bg --window ./local.orbimg 'a b' --tcp"] {
            let (code, text) = run_with_host(&mut fs, &mut host, cmd);
            assert_eq!(code, 0, "{cmd}: {text}");
            assert_eq!(text, "window|sample|a b|--tcp");
            assert!(!host.background);
        }
        for cmd in ["bg --window", "run --window sample", "bg --window telegram",
                    "bg --window other", "bg --window ./damaged", "bg --window ./jump",
                    "bg --window ./win.exe", "bg --window sample < damaged",
                    "bg --window /pkg/telegram.ready", "bg --window missing"] {
            let (code, text) = run_with_host(&mut fs, &mut host, cmd);
            assert_ne!(code, 0, "{cmd}: {text}");
            assert!(!text.contains("manual") && !text.contains("pinned|") && !host.background);
        }
        host.fail = true;
        assert!(run_with_host(&mut fs, &mut host, "bg --window sample").1.contains("denied window"));
        assert!(!host.background);
    }

    #[test]
    fn private_module_commands_preserve_arguments_output_and_no_fallback() {
        let mut bytes = sample_directory();
        let mut fs = volume();
        fs.create_file_path("/work/private", &bytes).unwrap();
        fs.create_dir_all("/pkg").unwrap();
        fs.create_file_path("/pkg/sample.orbimg", &bytes).unwrap();
        fs.create_file_path("/pkg/other.orbimg", &bytes).unwrap();
        let mut host = ManualTestHost { console: true, ..ManualTestHost::default() };
        assert_eq!(run(&mut fs, "which sample").1, "/pkg/sample.orbimg");
        for call in ["type other", "other", "run other"] {
            assert_eq!(run_with_host(&mut fs, &mut host, call).0, 1, "{call}");
            assert!(host.launched.is_none());
        }
        for call in ["sample 'arg one' two", "run sample 'arg one' two"] {
            let (code, text) = run_with_host(&mut fs, &mut host, call);
            assert_eq!(code, 27, "{text}");
            assert_eq!(text, "/pkg/sample.orbimg|arg one|two");
        }
        for call in ["run private 'arg one' two", "./private 'arg one' two"] {
            let (code, text) = run_with_host(&mut fs, &mut host, call);
            assert_eq!(code, 27, "{text}");
            assert_eq!(text.trim_end(), "/work/private|arg one|two");
        }
        let _ = run_with_host(&mut fs, &mut host, "./private out > out.txt");
        assert_eq!(fs.read_file_path("/work/out.txt").unwrap(), b"/work/private|out");
        let binary = b"\0A\xffB\xe2\x83\n";
        fs.create_file_path("/work/binary", binary).unwrap();
        fs.create_file_path("/work/win.exe",
            include_bytes!("../../orbita-compat/tests/examples/hello.exe")).unwrap();
        for pipeline in ["cat binary | ./private | run ./win.exe > exact",
                         "run private < binary | ./win.exe | cat > exact",
                         "cat binary | ./private < binary > exact"] {
            let _ = run_with_host(&mut fs, &mut host, pipeline);
            assert_eq!(fs.read_file_path("/work/exact").unwrap(), binary, "{pipeline}");
            fs.remove_path("/work/exact").unwrap();
        }
        let _ = run_with_host(&mut fs, &mut host, "cat binary > first | cat > second");
        assert_eq!(fs.read_file_path("/work/first").unwrap(), binary);
        assert!(fs.read_file_path("/work/second").unwrap().is_empty());
        host.fail = true;
        let (code, text) = run_with_host(&mut fs, &mut host, "./private");
        assert_ne!(code, 0);
        assert!(text.contains("denied command"), "{text}");
        host.console = false;
        assert_ne!(run_with_host(&mut fs, &mut host, "bg ./private").0, 0);
        bytes.pop();
        fs.replace_file_path("/work/private", &bytes).unwrap();
        let (code, text) = run_with_host(&mut fs, &mut host, "./private");
        assert_ne!(code, 0);
        assert!(text.contains("invalid ORBIMG command directory"), "{text}");
    }

    #[test]
    fn imported_console_is_never_reinterpreted_as_a_script_or_linux_file() {
        let mut fs = volume();
        let mut host = ManualTestHost { console: true, ..ManualTestHost::default() };
        for (src, dest, code) in [
            (include_bytes!("../../orbita-compat/tests/examples/hello.elf").as_slice(), "linux.orbimg", 23),
            (include_bytes!("../../orbita-compat/tests/examples/hello.exe").as_slice(), "win.orbimg", 27),
        ] {
            let bytes = orbita_compat::native::image::import(src).unwrap();
            let path = format!("/work/{dest}");
            fs.create_file_path(&path, &bytes).unwrap();
            let (status, out) = run_with_host(&mut fs, &mut host, &format!("run {dest} arg"));
            assert_eq!(status, code, "{out}");
            assert_eq!(out.trim_end(), format!("{path}|arg"));
            for bad in [format!("bg ./{dest}"), format!("./{dest}")] {
                host.console = bad.starts_with("bg");
                let (status, out) = run_with_host(&mut fs, &mut host, &bad);
                assert_ne!(status, 0);
                assert!(out.contains("ORBIMG"), "{out}");
            }
            host.console = true;
            fs.replace_file_path(&path, b"ORBIMG bad header").unwrap();
            let (status, out) = run_with_host(&mut fs, &mut host, &format!("./{dest}"));
            assert_ne!(status, 0);
            assert!(out.contains("ORBIMG"));
        }
    }

    #[test]
    fn desktop_pe_routes_only_console_programs_to_the_live_volume() {
        let mut fs = volume();
        fs.create_dir_all("/home/user").unwrap();
        fs.create_file_path("/home/user/tool.exe",
            include_bytes!("../../orbita-compat/tests/examples/hello.exe")).unwrap();
        fs.create_file_path("/home/user/ask.exe",
            include_bytes!("../../orbita-compat/tests/examples/window.exe")).unwrap();
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "test", "1M", "80x25", 1));
        env.enable_account_controls();
        env.set_cwd("/home/user");
        let mut host = ManualTestHost { console: true, console_write: Some("receipt"), ..Default::default() };
        let runtime = ShellRuntime::new();
        let mut out = CapturedOutput::default();
        runtime.execute_line(&mut env, &mut fs, &mut out, &mut host, "run ask.exe");
        assert_eq!(env.last_status(), 0);
        assert!(host.launched.is_none() && fs.stat_path("/home/user/receipt").is_err());
        assert!(env.take_ui_action().is_some());
        runtime.execute_line(&mut env, &mut fs, &mut out, &mut host, "run tool.exe");
        assert_eq!(env.last_status(), 27);
        assert!(env.take_ui_action().is_none());
        assert!(Arc::ptr_eq(&host.launched.unwrap(), &fs.file_version("/home/user/tool.exe").unwrap()));
        assert_eq!(fs.read_file_path("/home/user/receipt").unwrap(), b"/home/user/tool.exe");
    }

    #[test]
    fn reviewed_command_preserves_literal_arguments_and_refuses_interpreter_replay() {
        let mut fs = volume();
        fs.create_dir_all("/home/user").unwrap();
        fs.create_file_path("/home/user/tool.exe",
            include_bytes!("../../orbita-compat/tests/examples/hello.exe")).unwrap();
        let mut host = ManualTestHost { console: true, ..ManualTestHost::default() };
        let command = "compat run /home/user/tool.exe 'x y' Z";
        let (status, out) = run_with_host(&mut fs, &mut host, command);
        assert_eq!(status, 91);
        assert_eq!(out.trim_end(), "tool.exe|x y|Z");
        host.fail = true;
        let (status, out) = run_with_host(&mut fs, &mut host, command);
        assert_eq!(status, 1);
        assert!(out.contains(orbita_compat::Error::Address.describe(false)));
        assert!(!out.contains("Hello from Windows"));
    }

    #[test]
    fn foreground_console_uses_the_live_current_directory_only() {
        let mut fs = volume();
        fs.create_dir_all("/work/sub").unwrap();
        fs.create_dir_all("/pkg").unwrap();
        let bytes = include_bytes!("../../../assets/test-kit/hello.orbimg");
        fs.create_file_path("/pkg/tool.orbimg", bytes).unwrap();
        fs.create_file_path("/work/sub/tool", bytes).unwrap();
        let mut host = ManualTestHost { console: true, ..ManualTestHost::default() };
        for (line, name, path) in [
            ("tool", "named", "/pkg/tool.orbimg"),
            ("run ./tool", "direct", "/work/sub/tool"),
        ] {
            host.console_write = Some(name);
            let result = run_with_host(&mut fs, &mut host, &format!("cd sub && {line}"));
            assert_eq!(result.0, 23, "{line} {result:?}");
            assert_eq!(fs.read_file_path(&format!("/work/sub/{name}")).unwrap(), path.as_bytes());
            assert!(Arc::ptr_eq(&host.launched.take().unwrap(), &fs.file_version(path).unwrap()));
        }
        host.console_write = Some("blocked");
        for line in ["bg tool", "bg ./tool"] {
            assert_eq!(run_with_host(&mut fs, &mut host, &format!("cd sub && {line}")).0, 1);
            assert!(host.launched.is_none());
            assert!(fs.read_file_path("/work/sub/blocked").is_err());
        }
    }

    #[test]
    fn direct_console_files_keep_argv_status_and_byte_redirection_without_retry() {
        let mut fs = volume();
        let mut host = ManualTestHost { console: true, ..ManualTestHost::default() };
        fs.create_file_path("/work/tool", include_bytes!("../../../assets/test-kit/hello.orbimg")).unwrap();
        fs.create_file_path("/work/test.EXE", include_bytes!("../../orbita-compat/tests/examples/hello.exe")).unwrap();
        fs.create_file_path("/work/alias", include_bytes!("../../orbita-compat/tests/examples/hello.exe")).unwrap();
        fs.create_file_path("/work/broken", b"MZecho bad").unwrap();
        fs.create_file_path("/work/gui.exe", include_bytes!("../../orbita-compat/tests/examples/window.exe")).unwrap();
        for (command, code, output) in [
            ("./tool 'one two' 3", 23, "/work/tool|one two|3"),
            ("run test.EXE hi", 27, "/work/test.EXE|hi"),
            ("./alias", 27, "/work/alias|"),
        ] {
            let (status, out) = run_with_host(&mut fs, &mut host, command);
            assert_eq!(status, code, "{command}: {out}");
            assert_eq!(out.trim_end(), output);
            let path = output.split('|').next().unwrap();
            assert!(Arc::ptr_eq(&host.launched.take().unwrap(), &fs.file_version(path).unwrap()));
        }
        for (src, dst, status) in [("/work/tool", "cached", 23), ("/work/alias", "win", 27)] {
            let input = fs.file_version(src).unwrap();
            let image = if input.starts_with(b"ORBIMG") {
                input.as_ref().clone()
            } else {
                orbita_compat::native::image::import(&input).unwrap()
            };
            fs.create_file_path(&format!("/work/{dst}"), &image).unwrap();
            let (code, out) = run_with_host(&mut fs, &mut host, &format!("./{dst} ok"));
            assert_eq!(code, status, "{out}");
            assert!(alloc::sync::Arc::ptr_eq(&input, &fs.file_version(src).unwrap()));
        }
        let (status, _) = run_with_host(&mut fs, &mut host, "./tool 'a b' > capture");
        assert_eq!(status, 23);
        assert_eq!(fs.read_file_path("/work/capture").unwrap(), b"/work/tool|a b");
        for bad in ["./broken", "run ./gui.exe", "bg test.EXE", "bg ./alias"] {
            let (status, out) = run_with_host(&mut fs, &mut host, bad);
            assert_ne!(status, 0, "{bad}");
            assert!(out.contains("Windows"), "{bad}: {out}");
        }
        // A working native service must never see a renamed source file.
        for name in ["source", "renamed.exe", "renamed.orbimg"] {
            let raw = include_bytes!("../../orbita-compat/tests/examples/hello.elf");
            fs.create_file_path(&format!("/work/{name}"), raw).unwrap();
            let (code, out) = run_with_host(&mut fs, &mut host, &format!("./{name}"));
            assert_eq!(code, 1, "{name}");
            assert!(out.contains("prepare a Linux ORBIMG"), "{out}");
        }
        host.fail = true;
        let (status, out) = run_with_host(&mut fs, &mut host, "./tool");
        assert_ne!(status, 0);
        assert!(out.contains("private memory unavailable"));
        // Removing the direct service must leave no fallback handler.
        host.console = false;
        let reply = run_with_host(&mut fs, &mut host, "./tool");
        assert_ne!(reply.0, 0);
    }

    #[test]
    fn pinned_telegram_folder_is_explicit_literal_and_offline() {
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        fs.create_dir_all("/home/user/app data").unwrap();
        fs.create_file_path("/home/user/app data/selected", b"file").unwrap();
        fs.create_file_path("/home/user/outside", b"private").unwrap();
        let good = "bg --window-home '/home/user/app data' telegram";
        assert_ne!(run_with_host(&mut fs, &mut host, good).0, 0);
        fs.create_dir_all("/pkg").unwrap();
        host.telegram = true;
        assert_eq!(run_with_host(&mut fs, &mut host, good).1, "pinned|telegram|folder");
        for bad in [
            "bg --window telegram", "bg --window-home /home/user telegram",
            "bg --window-home /home/user/ telegram", "bg --window-home /home/user/missing telegram",
            "bg --window-home /home/user/outside telegram", "bg --window-home '/home/user/app data/..' telegram",
            "bg --window-home '/home/user/app data' telegram --tcp",
            "bg --window-home '/home/user/app data' telegram -workdir /home/user",
            "run --window-home '/home/user/app data' telegram",
            "bg --window-home '/home/user/app data' telegram < /home/user/outside",
        ] {
            assert_ne!(run_with_host(&mut fs, &mut host, bad).0, 0, "{bad}");
        }
        assert_eq!(run_with_host(&mut fs, &mut host, "bg telegram").1, "pinned|telegram|tcp=false");
        assert_eq!(run_with_host(&mut fs, &mut host, "bg telegram --tcp").1, "pinned|telegram|tcp=true");
    }

    #[test]
    fn a_user_file_never_registers_or_replaces_a_boot_desktop() {
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        fs.create_dir_all("/pkg").unwrap();
        fs.create_dir_all("/home/user/orbdata").unwrap();
        fs.create_file_path("/pkg/telegram.ready", b"untrusted").unwrap();
        for registered in [false, true] {
            host.telegram = registered;
            for command in ["which telegram", "bg telegram", "bg telegram --tcp",
                            "bg --window-home /home/user/orbdata telegram"] {
                assert_ne!(run_with_host(&mut fs, &mut host, command).0, 0, "{command}");
            }
        }
    }

    #[test]
    fn prepared_desktop_never_forwards_a_network_grant_as_an_argument() {
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        assert_ne!(run_with_host(&mut fs, &mut host, "bg telegram --tcp").0, 0);
        fs.create_dir_all("/pkg").unwrap();
        host.telegram = true;
        assert_eq!(run_with_host(&mut fs, &mut host, "bg telegram --tcp").1,
            "pinned|telegram|tcp=true");
        for bad in ["telegram --tcp", "bg telegram -quit --tcp", "bg telegram --tcp arg"] {
            assert_ne!(run_with_host(&mut fs, &mut host, bad).0, 0, "{bad}");
        }
        assert_eq!(run_with_host(&mut fs, &mut host, "bg telegram").1, "pinned|telegram|tcp=false");
        assert!(run_with_host(&mut fs, &mut host, "which telegram").1.contains("offline"));
    }

    #[test]
    fn short_commands_require_literal_images_and_preserve_builtin_and_manual_routes() {
        let mut fs = volume();
        fs.create_dir_all("/pkg").unwrap();
        let mut host = ManualTestHost { console: true, ..ManualTestHost::default() };
        let exe = include_bytes!("../../orbita-compat/tests/examples/hello.exe");
        let binary = orbita_compat::native::image::import(exe).unwrap();
        for name in ["xxd-win", "elf", "V8-engine", "telegram", "cat", "named", "test"] {
            fs.create_file_path(&format!("/pkg/{name}.orbimg"), &binary).unwrap();
        }
        fs.create_file_path("/pkg/source-file.orbimg", exe).unwrap();
        fs.create_file_path("/pkg/text.orbimg", b"echo injected").unwrap();
        fs.create_file_path("/work/xxd-win", b"echo injected").unwrap();
        fs.create_symlink_path("/pkg/alias.orbimg", "/pkg/xxd-win.orbimg").unwrap();
        assert_eq!(run(&mut fs, "which xxd-win").1, "/pkg/xxd-win.orbimg");
        assert_eq!(run(&mut fs, "type cat").1, "cat: builtin");
        assert_eq!(run(&mut fs, "which test").1, "test: builtin");
        assert_eq!(run_with_host(&mut fs, &mut host, "test 1 = 1").0, 0);
        assert_eq!(run_with_host(&mut fs, &mut host, "xxd-win 'a b'").1, "/pkg/xxd-win.orbimg|a b");
        assert_eq!(run_with_host(&mut fs, &mut host, "echo test | xxd-win > out").0, 27);
        assert_eq!(fs.read_file_path("/work/out").unwrap(), b"test");
        host.images.insert("named".into(), b"manual".to_vec());
        assert_eq!(run_with_host(&mut fs, &mut host, "run named").1, "manual\nnamed exited with code 0");
        assert_eq!(run_with_host(&mut fs, &mut host, "run cat").1, "/pkg/cat.orbimg|");
        host.launched = None;
        for bad in ["which elf", "elf x", "V8-engine", "alias", "source-file", "text", "which source-file",
                    "bg cat", "bg telegram --tcp"] {
            let (code, text) = run_with_host(&mut fs, &mut host, bad);
            assert_eq!(code, 1, "{bad}: {text}");
            assert!(!text.contains("injected") && !host.background && host.launched.is_none());
        }
    }

    #[test]
    fn old_delivery_media_cannot_enable_implicit_execution() {
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        fs.create_dir_all("/pkg").unwrap();
        fs.create_file_path("/pkg/elf.orbpkg", b"comparison").unwrap();
        fs.create_file_path("/work/missing", b"\x7fELF").unwrap();
        let image = include_bytes!("../../orbita-compat/tests/examples/hello.elf");
        fs.create_file_path("/work/tool", image).unwrap();
        for bad in ["./tool", "bg ./tool", "./missing", "bg telegram", "elf ./tool", "which bun"] {
            let (code, output) = run_with_host(&mut fs, &mut host, bad);
            assert_ne!(code, 0, "{bad}: {output}");
        }
        for name in ["elf", "node", "bun", "gdbus", "chrome", "steam-installer"] {
            assert!(!builtin_command_names().contains(&name));
            assert!(!transport::profile(name));
        }
    }

    #[test]
    fn a_manual_package_cannot_replace_the_pinned_tcp_target() {
        let mut fs = volume();
        fs.create_dir_all("/apps").unwrap();
        fs.create_file_path("/apps/telegram.orbpkg", b"staged").unwrap();
        let mut host = ManualTestHost::default();
        host.images.insert("telegram".into(), b"manual".to_vec());
        assert_ne!(run_with_host(&mut fs, &mut host, "bg telegram --tcp").0, 0);
        fs.create_dir_all("/pkg").unwrap();
        host.telegram = true;
        assert_eq!(run_with_host(&mut fs, &mut host, "bg telegram --tcp").1,
            "pinned|telegram|tcp=true");
        assert_eq!(run_with_host(&mut fs, &mut host, "bg telegram").1, "manual");
    }

    #[test]
    fn terminal_diagnostics_survive_redirects_without_becoming_pipeline_data() {
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        let runtime = ShellRuntime::new();
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "test", "1M", "80x25", 1));
        env.set_cwd("/work");
        for line in ["js -e 'bad()' > result", "js -e 'bad()' | cat > result"] {
            let mut out = CapturedOutput::default();
            runtime.execute_line(&mut env, &mut fs, &mut out, &mut host, line);
            assert_eq!(out.diagnostic.as_deref(), Some("TypeError: bad()"));
            assert!(out.text.is_empty());
            assert!(fs.read_file_path("/work/result").unwrap().is_empty());
            assert_eq!(env.last_status(), u32::from(!line.contains('|')));
        }
    }

    #[test]
    fn js_passes_one_immutable_script_and_does_not_dispatch_sdk_apps() {
        let mut fs = volume();
        fs.create_dir_all("/apps").unwrap();
        fs.create_file_path("/apps/browser.orbpkg", b"fixture").unwrap();
        let mut host = ManualTestHost::default();
        host.images.insert("browser".into(), b"fake".to_vec());
        assert_eq!(run_with_host(&mut fs, &mut host, "js -e '6 * 7'").1.trim(), "expression");
        assert_eq!(host.images["code"], b"6 * 7");
        assert!(host.images["lib"].is_empty());
        fs.replace_file_path("/work/test.js", b"print(0n)").unwrap();
        for line in ["js test.js", "js - < test.js", "cat test.js | js", "run browser --js test.js"] {
            host.images.remove("code");
            assert_eq!(run_with_host(&mut fs, &mut host, line).1.trim(), "script", "{line}");
            assert_eq!(host.images["code"], b"print(0n)");
        }
        host.images.remove("code");
        for line in ["js", "js -", "js -e", "js -e a b", "js missing", "js --node-libs test.js"] {
            assert_ne!(run_with_host(&mut fs, &mut host, line).0, 0, "{line}");
            assert!(!host.images.contains_key("code"));
        }
        host.fail = true;
        assert_ne!(run_with_host(&mut fs, &mut host, "js -e 42").0, 0);
    }

    #[test]
    fn js_node_libs_require_a_matching_digest_and_an_explicit_request() {
        use sha2::{Digest, Sha256};
        let mut fs = volume();
        let mut host = ManualTestHost::default();
        let libs = b"const answer = 42;";
        let key = format!("{:x}", Sha256::digest(libs));
        let dir = "/home/user/ports/node-libs";
        fs.create_dir_all(dir).unwrap();
        fs.replace_file_path(&format!("{dir}/active.txt"), key.as_bytes()).unwrap();
        let path = format!("{dir}/{key}.js");
        fs.replace_file_path(&path, libs).unwrap();
        let cmd = "js --node-libs -e answer";
        assert_eq!(run_with_host(&mut fs, &mut host, cmd).0, 0);
        assert_eq!(host.images["lib"], libs);
        assert_eq!(host.images["code"], b"answer");
        assert_eq!(run_with_host(&mut fs, &mut host, "js -e 1").0, 0);
        assert!(host.images["lib"].is_empty());
        fs.replace_file_path(&path, b"wrong").unwrap();
        assert_ne!(run_with_host(&mut fs, &mut host, cmd).0, 0);
        assert_eq!(host.images["code"], b"1");
    }

    #[test]
    fn browser_tools_pass_literal_arguments_to_the_guest() {
        let mut fs = volume();
        fs.create_dir_all("/apps").unwrap();
        fs.create_file_path("/apps/browser.orbpkg", b"fixture").unwrap();
        fs.create_file_path("/apps/cc.orbpkg", b"fixture").unwrap();
        let mut host = ManualTestHost::default();
        for (cmd, expected) in [
            ("ports check servo", "--ports|check|servo"),
            ("ports source servo", "--ports|source|servo"),
            ("ports build node-libs", "--ports|build|node-libs"),
            ("ports build node-libs --offline", "--ports|build|node-libs|--offline"),
            ("cc 'my app.c' -o prog.orbexec", "my app.c|-o|prog.orbexec"),
        ] {
            let (code, output) = run_with_host(&mut fs, &mut host, cmd);
            assert_eq!(code, 0);
            assert_eq!(output.lines().next(), Some(expected));
            assert!(!host.background);
            assert_eq!(output.contains("ports: jobs"), cmd.starts_with("ports"));
        }
        let (_, waiting) = run_with_host(&mut fs, &mut host, "ports --wait get bun");
        assert_eq!(waiting.lines().next(), Some("--ports|get|bun"));
        assert!(!waiting.contains("ports: jobs"));
        let (_, verified) = run_with_host(&mut fs, &mut host, "ports verify all");
        assert_eq!(verified.lines().next(), Some("--ports|verify|all"));
        assert!(!verified.contains("ports: jobs"));
        assert!(!host.background);
    }

    #[test]
    fn staged_bundle_runs_by_name() {
        let mut fs = volume();
        fs.create_dir_all("/apps").unwrap();
        fs.create_file_path("/apps/example.orbpkg", b"staged").unwrap();
        assert!(run_with_host(&mut fs, &mut ManualTestHost::default(), "run example").1.starts_with("staged"));
    }

    #[test]
    fn manual_commands_ignore_stale_registry_and_preserve_volatile_packages() {
        let mut fs = volume();
        for dir in ["/pkg", "/apps", "/var/lib/orbita/pkg"] { fs.create_dir_all(dir).unwrap(); }
        fs.create_file_path("/pkg/example.orbpkg", b"persistent").unwrap();
        fs.create_file_path("/pkg/ghost.orbpkg", b"not installed").unwrap();
        fs.create_file_path("/apps/example.orbexec", b"volatile").unwrap();
        fs.create_file_path("/var/lib/orbita/pkg/installed.txt", b"ghost").unwrap();
        let mut host = ManualTestHost::default();
        let (_, list) = run_with_host(&mut fs, &mut host, "pkg list");
        assert!(list.contains("ghost.orbpkg\n"));
        assert_eq!(run_with_host(&mut fs, &mut host, "pkg install example").0, 0);
        let (_, list) = run_with_host(&mut fs, &mut host, "pkg list");
        assert!(list.contains("persistent manual apps:\n  example\n"));
        assert!(run_with_host(&mut fs, &mut host, "run example").1.starts_with("persistent\n"));
        assert!(run_with_host(&mut fs, &mut host, "run /apps/example.orbexec").1.starts_with("volatile\n"));
        assert_eq!(run_with_host(&mut fs, &mut host, "pkg remove example").0, 0);
        assert_ne!(run_with_host(&mut fs, &mut host, "pkg remove example").0, 0);
        assert_eq!(fs.read_file_path("/apps/example.orbexec").unwrap(), b"volatile");
    }

    #[test]
    fn a_persistent_error_must_not_fall_back_to_a_volatile_image() {
        let mut fs = volume();
        fs.create_dir_all("/pkg").unwrap();
        fs.create_dir_all("/apps").unwrap();
        fs.create_file_path("/pkg/example.orbpkg", b"new").unwrap();
        fs.create_file_path("/apps/example.orbexec", b"volatile").unwrap();
        let mut host = ManualTestHost { fail: true, ..ManualTestHost::default() };
        assert_ne!(run_with_host(&mut fs, &mut host, "pkg install example").0, 0);
        let (status, output) = run_with_host(&mut fs, &mut host, "run example");
        assert_ne!(status, 0);
        assert!(output.contains("test storage error"));
        assert!(!output.contains("volatile"));
        assert!(host.images.is_empty());
    }

    #[test]
    fn first_package_install_creates_apps_without_mutating_delivery() {
        let mut fs = volume();
        fs.create_dir_all("/pkg").unwrap();
        fs.create_dir_all("/var/lib/orbita/pkg").unwrap();
        let bytes = b"ORBEXEC\0fixture\xff";
        fs.create_file_path("/pkg/example.orbpkg", bytes).unwrap();
        assert!(fs.list_path("/apps").is_err());
        let (status, output) = run(&mut fs, "pkg install missing");
        assert_ne!(status, 0);
        assert!(output.contains("not in /pkg"));
        assert!(fs.list_path("/apps").is_err());
        let (status, output) = run(&mut fs, "pkg install example.orbpkg");
        assert_eq!(status, 0);
        assert!(output.contains("pkg: installed"));
        assert_eq!(fs.read_file_path("/apps/example.orbexec").unwrap(), bytes);
        assert_eq!(fs.read_file_path("/pkg/example.orbpkg").unwrap(), bytes);
        assert!(fs.read_file_path("/var/lib/orbita/pkg/installed.txt").is_err());
    }

    #[test]
    fn first_package_install_preserves_a_file_at_the_apps_path() {
        let mut fs = volume();
        fs.create_dir_all("/pkg").unwrap();
        fs.create_file_path("/pkg/example.orbpkg", b"example").unwrap();
        fs.create_file_path("/apps", b"user file").unwrap();
        let (status, output) = run(&mut fs, "pkg install example");
        assert_ne!(status, 0);
        assert!(output.contains("prepare /apps failed"));
        assert_eq!(fs.read_file_path("/apps").unwrap(), b"user file");
    }

    #[test]
    fn full_volume_leaves_old_file_intact_across_real_commands() {
        let block_size = BlockSize(512);
        let mut fs = MemoryVolume::new(VolumeId(1), block_size, 22, FsCapabilities { block_size, features: &[] });
        fs.create_dir_all("/work").unwrap();
        fs.replace_file_path("/work/notes", b"original").unwrap();
        fs.replace_file_path("/work/payload", &[b'y'; 1024]).unwrap();
        fs.replace_file_path("/work/fill", &[0; 512]).unwrap();
        assert_eq!(fs.volume_stats().space.free_blocks, 0);
        for command in ["cp payload notes", "cat payload > notes", "cat payload >> notes"] {
            assert_ne!(run(&mut fs, command).0, 0, "{command}");
            assert_eq!(fs.read_file_path("/work/notes").unwrap(), b"original");
        }
        let too_long = "z".repeat(600);
        assert_ne!(run(&mut fs, &alloc::format!("append notes {too_long}")).0, 0);
        assert_ne!(run(&mut fs, &alloc::format!("write notes {too_long}")).0, 0);
        assert_eq!(fs.read_file_path("/work/notes").unwrap(), b"original");
        assert_eq!(run(&mut fs, "cat > notes").0, 0);
        assert!(fs.read_file_path("/work/notes").unwrap().is_empty());
        assert_eq!(run(&mut fs, "echo hello >> new-note").0, 0);
        assert_eq!(fs.read_file_path("/work/new-note").unwrap(), b"hello");
    }

    #[test]
    fn touch_preserves_existing_bytes_and_creates_multiple_empty_files() {
        let mut fs = volume();
        let content = b"original\x00 bytes\r\n";
        fs.create_file_path("/work/notes two.txt", content).unwrap();
        let (status, out) = run(&mut fs, r#"touch "notes two.txt" new.log new-two.log . /"#);
        assert_eq!(status, 0);
        assert!(out.is_empty());
        assert_eq!(fs.read_file_path("/work/notes two.txt").unwrap(), content);
        assert!(fs.read_file_path("/work/new.log").unwrap().is_empty());
        assert!(fs.read_file_path("/work/new-two.log").unwrap().is_empty());
        assert_ne!(run(&mut fs, r#"touch "notes two.txt/child""#).0, 0);
        assert_ne!(run(&mut fs, "touch missing/").0, 0);
        assert!(fs.read_file_path("/work/missing").is_err());
        assert_eq!(fs.read_file_path("/work/notes two.txt").unwrap(), content);
    }

    #[test]
    fn cat_pipeline_preserves_exact_text_and_empty_input() {
        let mut fs = volume();
        fs.create_file_path("/work/first", "α".as_bytes()).unwrap();
        fs.create_file_path("/work/empty", b"").unwrap();
        fs.create_file_path("/work/second", b"beta\r\n\n").unwrap();
        fs.create_file_path("/work/stdin", "γ".as_bytes()).unwrap();

        assert_eq!(run(&mut fs, "cat first empty second - < stdin | cat > result").0, 0);
        assert_eq!(fs.read_file_path("/work/result").unwrap(), "αbeta\r\n\nγ".as_bytes());
        assert_eq!(run(&mut fs, "cat empty | cat > empty-result").0, 0);
        assert!(fs.read_file_path("/work/empty-result").unwrap().is_empty());
        assert!(run(&mut fs, "cat empty").1.is_empty());
    }
}
