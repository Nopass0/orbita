//! Resolve x86-64 console executables without shell re-tokenisation, staging
//! their bytes in the terminal or looking up another application by name.
use super::{
    Arc, CommandResult, ConsoleOutput, MemoryVolume, ShellEnvironment, ShellHost, String, Vec,
    format, run_result,
};

pub(super) fn profile(name: &str) -> bool {
    name == "telegram"
}

/// Short names resolve to regular delivery files only. A matching source
/// file, script, alias or differently named command must never trigger an
/// implicit import or shell evaluation. The launch still checks all pages.
pub(super) fn delivered(fs: &MemoryVolume, name: &str) -> Option<String> {
    use orbita_abi::image::command;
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
    } else {
        orbita_compat::native::image::read(&data).ok()?;
    }
    Some(path)
}

/// A short name must match the embedded program. Explicit paths can use
/// other file names, but never symlinks, raw input formats or SDK bundles.
pub(super) fn window(
    env: &ShellEnvironment,
    fs: &MemoryVolume,
    host: &mut dyn ShellHost,
    args: &[String],
) -> CommandResult {
    use orbita_abi::image::command;
    let Some((name, args)) = args.split_first() else {
        return CommandResult::err("bg --window NAME [ARGS]", None);
    };
    let explicit = name.contains('/') || name.ends_with(".orbimg");
    let path = if explicit {
        super::resolve_path(env.cwd(), name)
    } else if command::delivery_name(name) && !profile(name) {
        format!("/pkg/{name}.orbimg")
    } else {
        return CommandResult::err("bg: invalid window name", None);
    };
    let file = fs.metadata_literal_file(&path).and_then(|_| fs.file_version(&path));
    let Ok(data) = file else {
        return CommandResult::err("bg: window image not found", None);
    };
    let Ok(dir) = command::Directory::read(&data) else {
        return CommandResult::err("bg: expected a Wayland ORBIMG v5", None);
    };
    let program = dir.program.name;
    if (!explicit && program != name) || !command::delivery_name(program)
        || program.eq_ignore_ascii_case("telegram")
    {
        return CommandResult::err("bg: reserved or mismatched window name", None);
    }
    result(true, name, host.start_window(env, data, args))
}

// Source-file classification only. The importer validates all program
// headers and the kernel accepts the resulting ORBIMG console plan.
fn amd64(file: &[u8]) -> bool {
    file.len() >= 64
        && file.starts_with(b"\x7fELF\x02\x01\x01")
        && matches!(file[7], 0 | 3)
        && matches!(&file[16..24], [2 | 3, 0, 62, 0, 1, 0, 0, 0])
        && file[52..56] == [64, 0, 56, 0]
        && file[56..58] != [0, 0]
}

pub(super) fn path(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    path: &str,
    args: &[String],
    background: bool,
    stdin: Option<Arc<Vec<u8>>>,
) -> Option<CommandResult> {
    let data = fs.file_version(path).ok()?;
    if data.starts_with(&orbita_abi::image::command::MAGIC) {
        if background {
            return Some(CommandResult::err(
                "run: ORBIMG commands require the foreground",
                None,
            ));
        }
        if orbita_abi::image::command::Directory::read(&data).is_err() {
            return Some(CommandResult::err(
                "run: invalid ORBIMG command directory",
                None,
            ));
        }
        return Some(streams(
            path,
            host.exec_bundle(env, path, data, args, stdin),
        ));
    }
    let windows = data.starts_with(b"MZ");
    let imported = data.starts_with(b"ORBIMG");
    if !imported && !windows && !data.starts_with(b"\x7fELF") {
        return None;
    }
    if !imported && !windows && !amd64(&data) {
        return Some(CommandResult::err(
            "run: unsupported ELF image (expected x86-64)",
            None,
        ));
    }
    if !background
        && let Ok(Some(execution)) = orbita_compat::native::image::prepare(&data, |image| {
            host.exec_console(env, path, image, args, stdin)
        })
    {
        return Some(streams(path, execution));
    }
    if imported {
        return Some(CommandResult::err(
            "run: invalid ORBIMG console file or direct foreground launch unavailable",
            None,
        ));
    }
    if windows {
        return Some(CommandResult::err(
            "run: expected a supported foreground Windows x64 console program (see compat inspect)",
            None,
        ));
    }
    Some(CommandResult::err(
        if background {
            "run: console images require a foreground command"
        } else {
            "run: unsupported Linux console image or native entry unavailable (see compat inspect)"
        },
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
    if tcp && (!background || args.len() != 1 || !prepared(fs)) {
        return CommandResult::err(
            "use bg telegram --tcp with the native boot profile and no other arguments",
            None,
        );
    }
    if program == "telegram" && (tcp || args.is_empty()) && prepared(fs) {
        if !background {
            return CommandResult::err("use bg telegram to open the desktop window", None);
        }
        return result(true, program, host.start_telegram(env, fs, tcp));
    }
    CommandResult::err("use bg telegram [--tcp] with the native boot profile", None)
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
    let diagnostic = String::from_utf8_lossy(&stderr[..stderr.len().min(4096)])
        .lines()
        .find(|line| !line.trim().is_empty())
        .map(|line| {
            line.chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect::<String>()
        })
        .filter(|s| !s.is_empty());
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
            clear_screen: false,
        },
        other => run_result(background, program, other),
    }
}

fn prepared(fs: &MemoryVolume) -> bool {
    fs.metadata_literal_file("/pkg/telegram.ready").is_ok()
}

/// Report whether the desktop volume is present. The kernel checks the
/// pinned source and the SHA-256 table independently before execution.
pub(super) fn installed(fs: &MemoryVolume, name: &str) -> Option<String> {
    if name == "telegram" && prepared(fs) {
        return Some(String::from(
            "telegram: Linux x86-64 · /pkg/telegram.ready (offline by default, bg telegram --tcp for public TCP)",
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

    #[test]
    fn file_classification_uses_the_image_not_its_suffix() {
        let sample = include_bytes!("../../../orbita-compat/tests/examples/hello.elf");
        assert!(amd64(sample));
        for len in 0..64 {
            assert!(!amd64(&sample[..len]));
        }
        for (offset, value) in [(4, 1), (5, 2), (7, 9), (16, 1), (18, 183), (54, 0)] {
            let mut header = sample[..64].to_vec();
            header[offset] = value;
            assert!(!amd64(&header));
        }
    }
}
