//! Resolve x86-64 console executables without shell re-tokenisation, staging
//! their bytes in the terminal or looking up another application by name.
use super::{
    Arc, CommandResult, ConsoleOutput, Launch, MemoryVolume, ShellEnvironment, ShellHost, String, Vec,
    format, run_result,
};
use orbita_abi::image::command;
use orbita_compat::native::image;

mod window;
pub use window::{WindowRead, WindowSource, WindowTurn};

pub(super) fn profile(name: &str) -> bool {
    name == "telegram"
}

enum Delivery<'a> {
    Bundle(Arc<Vec<u8>>),
    Console(image::ConsoleImage<'a>),
}

/// Keep the checked version alive through the callback. A console plan
/// borrows that version, and a bundle passes the same buffer to the host.
/// The snapshot owns its bytes independently of the borrowed live volume.
fn with_delivery<T>(
    fs: &mut MemoryVolume,
    name: &str,
    use_image: impl FnOnce(&mut MemoryVolume, String, Delivery<'_>) -> T,
) -> Option<T> {
    if profile(name) || !command::delivery_name(name) {
        return None;
    }
    let path = format!("/pkg/{name}.orbimg");
    fs.metadata_literal_file(&path).ok()?;
    let data = fs.file_version(&path).ok()?;
    if data.starts_with(&command::MAGIC) {
        if command::Directory::read(&data).ok()?.program.name != name {
            return None;
        }
        return Some(use_image(fs, path, Delivery::Bundle(data)));
    }
    // prepare also accepts PE sources on explicit paths. A short name
    // must never trigger an implicit import.
    if !data.starts_with(&image::MAGIC) {
        return None;
    }
    image::prepare(&data, |plan| use_image(fs, path, Delivery::Console(plan))).ok()
}

pub(super) fn delivered(fs: &mut MemoryVolume, name: &str) -> Option<String> {
    with_delivery(fs, name, |_, path, _| path)
}

pub(super) fn run_delivered(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    name: &str,
    args: &[String],
    background: bool,
    stdin: Option<Arc<Vec<u8>>>,
) -> Option<CommandResult> {
    with_delivery(fs, name, |fs, path, delivery| match delivery {
        Delivery::Bundle(data) => bundle(env, fs, host, &path, data, args, background, stdin),
        Delivery::Console(plan) => {
            if !background && let Some(execution) = host.exec_console(env, fs, &path, plan, args, stdin)
            {
                streams(&path, execution)
            } else {
                CommandResult::err(CONSOLE_UNAVAILABLE, None)
            }
        }
    })
}

/// A short name must match the embedded program. Explicit paths can use
/// other file names, but never symlinks or SDK bundles.
pub(super) fn window(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    args: &[String],
    folder: Option<&str>,
) -> CommandResult {
    let Some((name, args)) = args.split_first() else {
        return CommandResult::err("bg --window NAME [ARGS]", None);
    };
    // A named Telegram window gets a dedicated, offline data directory.
    // Do not search manual packages, forward any argv, or expose the
    // complete login. Reuse the same literal selection as other windows.
    if profile(name) {
        let Some(path) = folder.filter(|p| p.starts_with("/home/user/")) else {
            return CommandResult::err("use bg --window-home /home/user/DIR telegram", None);
        };
        if !args.is_empty() || !host.telegram_registered(fs) {
            return CommandResult::err("telegram needs the native boot profile and no extra arguments", None);
        }
        let uid = env.login_uid().filter(|uid| *uid != 0).unwrap_or(1000);
        let Ok(grant) = orbita_fs::DesktopGrant::select(fs, uid, path) else {
            return CommandResult::err("bg: desktop folder unavailable", None);
        };
        return result(true, name, host.start_telegram_in(env, fs, grant));
    }
    let explicit = name.contains('/') || name.ends_with(".orbimg");
    let path = if explicit {
        super::resolve_path(env.cwd(), name)
    } else if command::delivery_name(name) {
        format!("/pkg/{name}.orbimg")
    } else {
        return CommandResult::err("bg: invalid window name", None);
    };
    let source = match WindowSource::select(fs, &path, (!explicit).then_some(name.as_str())) {
        Ok(source) => source,
        Err(reason) => return CommandResult::err(reason, None),
    };
    // The folder is an explicit shell operand, never an environment variable
    // or a program argument. Do not normalize a path into a broader grant.
    let uid = env.login_uid().filter(|uid| *uid != 0).unwrap_or(1000);
    let grant = match folder.map(|path| orbita_fs::DesktopGrant::select(fs, uid, path)).transpose() {
        Ok(selected) => selected,
        Err(_) => return CommandResult::err("bg: desktop folder unavailable", None),
    };
    #[cfg(feature = "source-desktop")]
    if path.starts_with("/programs/") {
        // A mounted source must be named literally, with no package search,
        // normalization or implicit access to the rest of the user's files.
        if path != *name || !image::source::mounted_program(&path)
            || folder.is_some_and(|p| !p.starts_with("/home/user/"))
        {
            return CommandResult::err("bg: expected a literal program path", None);
        }
        #[cfg(feature = "source-desktop-disk")]
        if fs.file_source(&path).is_ok_and(|source| source.range_failed() || source.range_len().is_some()) {
            let Ok(file) = image::source::selected_source(fs, uid, &path) else {
                return CommandResult::err("bg: mounted program unavailable", None);
            };
            return result(true, name, host.start_mounted_window(env, fs, &path, file, args, grant));
        }
        let Ok(version) = image::source::desktop_file(fs, uid, &path) else {
            return CommandResult::err("bg: mounted program unavailable", None);
        };
        return result(true, name, host.start_source_window(env, fs, &path, version, args, grant));
    }
    #[cfg(feature = "source-window")]
    if let Some(version) = source.local_source() {
        if !path.starts_with("/home/user/") || path.ends_with(".orbimg")
            || name.split('/').any(|part| part == "..")
        {
            return CommandResult::err("bg: expected an explicit home executable", None);
        }
        if folder.is_some_and(|p| !p.starts_with("/home/user/")) {
            return CommandResult::err("bg: choose a directory inside your home", None);
        }
        return result(true, name, host.start_source_window(env, fs, &path, version, args, grant));
    }
    result(true, name, host.open_window(env, fs, source, args, grant))
}

const CONSOLE_UNAVAILABLE: &str =
    "run: invalid ORBIMG console file or direct foreground launch unavailable";

fn bundle(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    path: &str,
    data: Arc<Vec<u8>>,
    args: &[String],
    background: bool,
    stdin: Option<Arc<Vec<u8>>>,
) -> CommandResult {
    if background {
        return CommandResult::err("run: ORBIMG commands require the foreground", None);
    }
    streams(path, host.exec_bundle(env, fs, path, data, args, stdin))
}

pub(super) fn path(
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    path: &str,
    data: Arc<Vec<u8>>,
    args: &[String],
    launch: Launch,
    stdin: Option<Arc<Vec<u8>>>,
) -> Option<CommandResult> {
    let background = launch == Launch::Background;
    if data.starts_with(&command::MAGIC) {
        if !background && command::Directory::read(&data).is_err() {
            return Some(CommandResult::err(
                "run: invalid ORBIMG command directory",
                None,
            ));
        }
        return Some(bundle(env, fs, host, path, data, args, background, stdin));
    }
    // A legacy source must not fall through to a generic package handler
    // under any basename. Only an explicitly enabled user-mode reader
    // can inspect an executable in the current desktop user's own home.
    if data.starts_with(b"\x7fELF") {
        #[cfg(feature = "source-plan")]
        if !background && path.starts_with("/home/user/") && !path.ends_with(".orbimg") {
            return Some(streams(path, host.exec_source(env, fs, path, data, args, stdin)));
        }
        return Some(CommandResult::err(
            "run: prepare a Linux ORBIMG on the build host",
            None,
        ));
    }
    let imported = data.starts_with(b"ORBIMG");
    if !imported && !data.starts_with(b"MZ") {
        return None;
    }
    if !background {
        let execution = if launch == Launch::DesktopFile && !imported
            && args.is_empty() && stdin.is_none() && orbita_compat::user_path(path)
        {
            match image::desktop_pe(&data) {
                Ok(image::DesktopPe::Review) => {
                    // Only the literal path crosses this boundary. Packages
                    // checks and pins its own snapshot before displaying it.
                    return Some(super::compat::desktop_review(env, fs, path));
                }
                Ok(image::DesktopPe::Console(plan)) => host.exec_console(env, fs, path, plan, args, stdin),
                Err(_) => None,
            }
        } else {
            image::prepare(&data, |plan| host.exec_console(env, fs, path, plan, args, stdin))
                .ok().flatten()
        };
        if let Some(execution) = execution {
            return Some(streams(path, execution));
        }
    }
    if imported {
        return Some(CommandResult::err(CONSOLE_UNAVAILABLE, None));
    }
    Some(CommandResult::err(
        "run: expected a supported foreground Windows x64 console program (see compat inspect)",
        None,
    ))
}

pub(super) fn launch(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    program: &str,
    args: &[String],
    background: bool,
) -> CommandResult {
    // A grant belongs to one pinned desktop launch. Never forward the
    // option to installed programs or combine it with application args.
    let tcp = program == "telegram" && args.iter().any(|a| a == "--tcp");
    if tcp && (!background || args.len() != 1 || !host.telegram_registered(fs)) {
        return CommandResult::err(
            "use bg telegram --tcp with the native boot profile and no other arguments",
            None,
        );
    }
    if program == "telegram" && (tcp || args.is_empty()) && host.telegram_registered(fs) {
        if !background {
            return CommandResult::err("use bg telegram to open the desktop window", None);
        }
        return result(true, program, host.start_telegram(env, fs, tcp));
    }
    CommandResult::err("use bg telegram [--tcp] with the native boot profile", None)
}

pub(super) fn diagnostic_line(stderr: &[u8]) -> Option<String> {
    String::from_utf8_lossy(&stderr[..stderr.len().min(4096)])
        .lines()
        .find(|line| !line.trim().is_empty())
        .map(|line| {
            line.chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect::<String>()
        })
        .filter(|s| !s.is_empty())
}

// Only one bounded line of stderr goes to the terminal or status bar.
// The standard output stays intact until display.
pub(super) fn streams(path: &str, execution: Result<ConsoleOutput, String>) -> CommandResult {
    let output = match execution {
        Ok(value) => value,
        Err(why) => return result(false, path, Err(why)),
    };
    let ConsoleOutput {
        status,
        stdout,
        stderr,
    } = output;
    let diagnostic = diagnostic_line(&stderr);
    let message = diagnostic.clone().unwrap_or_else(|| {
        if status == 0 {
            "ok".into()
        } else {
            format!("{path} exited with code {status}")
        }
    });
    CommandResult {
        stdout,
        status: status.unsigned_abs(),
        status_text: Some(message),
        diagnostic,
        builtin_error: false,
        clear_screen: false,
    }
}

/// Keep process diagnostics out of pipes, substitutions and redirected data.
pub(super) fn result(
    background: bool,
    program: &str,
    execution: Result<(i32, String), String>,
) -> CommandResult {
    match execution {
        Ok((code, stdout)) if !background => CommandResult {
            stdout: stdout.into_bytes(),
            status: code.unsigned_abs(),
            status_text: Some(if code == 0 {
                String::from("ok")
            } else {
                format!("{program} exited with code {code}")
            }),
            diagnostic: None,
            builtin_error: false,
            clear_screen: false,
        },
        other => run_result(background, program, other),
    }
}

/// Query the registered desktop without opening or staging its contents.
pub(super) fn installed(fs: &MemoryVolume, host: &dyn ShellHost, name: &str) -> Option<String> {
    if name == "telegram" && host.telegram_registered(fs) {
        return Some(String::from(
            "telegram: Linux x86-64 · registered boot profile (offline by default, bg telegram --tcp for public TCP)",
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_status_is_separate_from_console_bytes() {
        let run = result(
            false,
            "sample",
            Ok((23, String::from("Hello from Linux\n"))),
        );
        assert_eq!(run.stdout, b"Hello from Linux\n");
        assert_eq!(run.status, 23);
        assert!(run.status_text.unwrap().ends_with("23"));
        assert!(
            result(false, "quiet", Ok((0, String::new())))
                .stdout
                .is_empty()
        );
    }
}
