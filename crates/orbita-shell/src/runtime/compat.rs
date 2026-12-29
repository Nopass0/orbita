//! Explicit program compatibility commands. File association only opens a
//! review. A literal `compat run` opts in to a text-only program.
use super::*;
use orbita_compat::{Error, Task, storage};

fn prepare(fs: &MemoryVolume, cwd: &str, file: &str, tail: &[String]) -> Result<Task, Error> {
    storage::snapshot(fs, &resolve_path(cwd, file), tail)
}

/// Only the shell resolves user-selected stdin. The program receives only
/// a private stream of bytes. Paths are never forwarded as implicit arguments.
fn prepare_run(fs: &MemoryVolume, cwd: &str, file: &str, tail: &[String]) -> Result<Task, Error> {
    match (file, tail) {
        ("--stdin", [input, program, args @ ..]) => {
            let task = prepare(fs, cwd, program, args)?;
            storage::with_stdin(fs, task, &resolve_path(cwd, input))
        }
        ("--input", [input, program, args @ ..]) => {
            let task = prepare(fs, cwd, program, args)?;
            storage::with_input(fs, task, &resolve_path(cwd, input))
        }
        ("--stdin" | "--input", _) => Err(Error::Arguments),
        _ => prepare(fs, cwd, file, tail),
    }
}

/// Copy the selected program for a single interactive run. Scripts,
/// substitutions and redirections stay with the bounded shell path.
pub fn interactive_compat(fs: &MemoryVolume, cwd: &str, line: &str) -> Option<Result<Task, Error>> {
    let args = literal_arguments(line, "compat")?;
    let [verb, file, tail @ ..] = &args[..] else {
        return None;
    };
    if verb != "run" {
        return None;
    }
    Some(prepare_run(fs, cwd, file, tail))
}

/// A single literal output path may be captured for a foreground tab.
/// The receipt stays in the GUI and authorizes no callbacks from the worker.
pub fn interactive_compat_job(
    fs: &MemoryVolume,
    cwd: &str,
    line: &str,
) -> Option<Result<orbita_compat::Invocation, Error>> {
    let (args, output) = literal_output(line, "compat")?;
    let [verb, file, tail @ ..] = &args[..] else {
        return None;
    };
    if verb != "run" {
        return None;
    }
    Some(prepare_run(fs, cwd, file, tail).and_then(|task| {
        let destination = output
            .map(|name| orbita_compat::Destination::capture(fs, resolve_path(cwd, &name)))
            .transpose()?;
        Ok(orbita_compat::Invocation { task, destination })
    }))
}

// Shape alone cannot start a window. The file must also pass the
// native Win64 validator and a separate review by the desktop owner.
pub(super) fn line_launch(env: &ShellEnvironment, script: &ShellScript) -> Launch {
    if env.interactive_accounts
        && let [pipeline] = &script.pipelines[..]
        && let [command] = &pipeline.commands[..]
        && command.assignments.is_empty()
        && command.redirects.is_empty()
        && let Some(name) = &command.name
    {
        let file = match (name.word.as_str(), &command.args[..]) {
            ("run", [file]) => file.word.as_str(),
            (path, []) if path.starts_with("./") || path.starts_with('/') => path,
            _ => return Launch::Foreground,
        };
        if file.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("exe"))
            && !file.contains(['$', '`', '\n', '\r'])
            && !file.split('/').any(|part| part == "..")
        {
            return Launch::DesktopFile;
        }
    }
    Launch::Foreground
}

pub(super) fn desktop_review(
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    path: &str,
) -> CommandResult {
    // Check the signed-in owner, including directory traversal and ACLs.
    // Aliases, elevated files and desktop-private paths are rejected.
    let uid = env.login_uid().filter(|uid| *uid != 0).unwrap_or(1000);
    let access = orbita_fs::DesktopFiles::bind(fs, uid)
        .and_then(|home| home.lookup(path, orbita_fs::AccessRequest::READ));
    if !access.is_ok_and(|m| m.is_file()) {
        return CommandResult::err(Error::Storage.describe(false), None);
    }
    request_review(env, path.into())
}

fn request_review(env: &mut ShellEnvironment, path: String) -> CommandResult {
    if !orbita_compat::user_path(&path) {
        return CommandResult::err(Error::Storage.describe(false), None);
    }
    match env.request_ui("compat", &[path]) {
        Ok(()) => CommandResult::ok(String::from("compat: review in Packages"), None),
        Err(e) => CommandResult::err(e, None),
    }
}

pub(super) fn command(
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    args: &[String],
    host: &mut dyn ShellHost,
) -> CommandResult {
    let usage = || {
        CommandResult::err(
            "compat import FILE DEST | compat inspect FILE | compat open FILE | compat run [--stdin INPUT | --input INPUT] FILE [args]",
            None,
        )
    };
    let [verb, file, tail @ ..] = args else {
        return usage();
    };
    match verb.as_str() {
        "import" if tail.len() == 1 => {
            let src = resolve_path(env.cwd(), file);
            let dst = resolve_path(env.cwd(), &tail[0]);
            if !orbita_compat::user_path(&dst)
                || !(orbita_compat::user_path(&src) || src.starts_with("/pkg/"))
            {
                return CommandResult::err(
                    "compat import: use a personal destination and a personal or delivery source",
                    None,
                );
            }
            if fs.metadata_literal_file(&src).is_err() {
                return CommandResult::err(
                    "compat import: expected a regular file without aliases",
                    None,
                );
            }
            let Ok(bytes) = fs.file_version(&src) else {
                return CommandResult::err("compat import: cannot read the program", None);
            };
            if !bytes.starts_with(b"MZ") {
                return CommandResult::err(
                    "compat import: use PE32+ input or prepare a Linux ORBIMG on the build host",
                    None,
                );
            }
            let output = match orbita_compat::native::image::import(&bytes) {
                Ok(data) => data,
                Err(_) => {
                    return CommandResult::err(
                        "compat import: unsupported x86-64 executable",
                        None,
                    );
                }
            };
            let len = output.len();
            match fs.create_file_owned_exclusive(&dst, output) {
                Ok(()) => CommandResult::ok(format!("{dst} ORBIMG x86-64 ({len} bytes)"), None),
                Err(e) => CommandResult::err(&format!("compat import: {e:?}"), None),
            }
        }
        "open" if tail.is_empty() => request_review(env, resolve_path(env.cwd(), file)),
        "inspect" if tail.is_empty() => {
            let path = resolve_path(env.cwd(), file);
            if orbita_compat::user_path(&path)
                && fs.metadata_literal_file(&path).is_ok()
                && let Ok(data) = fs.file_version(&path)
                && data.starts_with(b"ORBIMG")
            {
                return match orbita_compat::native::image::read(&data) {
                    Ok(p) => CommandResult::ok(
                        format!(
                            "ORBIMG x86-64 {:?} ABI, {} regions, {} bytes, foreground only, signature unverified",
                            p.platform(),
                            p.regions().len(),
                            data.len()
                        ),
                        None,
                    ),
                    Err(_) => {
                        CommandResult::err("compat inspect: invalid ORBIMG console image", None)
                    }
                };
            }
            let info = match prepare(fs, env.cwd(), file, tail).and_then(|t| t.inspect()) {
                Ok(v) => v,
                Err(e) => return CommandResult::err(&e.diagnostic(false), None),
            };
            let mut lines = vec![
                format!("{} · {}", info.title(), info.architecture()),
                format!(
                    "file {} B, mapped {} B in {} regions",
                    info.size, info.mapped, info.regions
                ),
                format!("interface {}", info.interface),
                String::from(if info.requires_window() {
                    "requires compat open, signature unverified, no files or network"
                } else {
                    "console, signature unverified, no implicit files or network"
                }),
            ];
            if !info.imports.is_empty() {
                lines.push(format!("imports {}", info.imports.join(", ")))
            }
            CommandResult::ok(lines.join("\n"), None)
        }
        "run" => match prepare_run(fs, env.cwd(), file, tail).and_then(|task| {
            host.exec_reviewed(&task)
                .unwrap_or_else(|| task.run_inline())
        }) {
            Ok(mut output) => {
                let text = output.take_transcript();
                // The script engine currently exposes a single output pipe.
                let mut result =
                    CommandResult::ok(text, Some(format!("compat exit {}", output.code)));
                result.status = output.code;
                result
            }
            Err(e) => CommandResult::err(&e.diagnostic(false), None),
        },
        _ => usage(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

    fn setup() -> (ShellEnvironment, MemoryVolume) {
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "gpu", "1M", "80x25", 1));
        env.set_cwd("/home/user");
        let block = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block,
            2048,
            FsCapabilities {
                block_size: block,
                features: &[],
            },
        );
        fs.create_dir_all(env.cwd()).unwrap();
        fs.replace_file_path(
            "/home/user/hello",
            include_bytes!("../../../../assets/test-kit/hello.orbimg"),
        )
        .unwrap();
        fs.replace_file_path(
            "/home/user/hello.exe",
            include_bytes!("../../../orbita-compat/tests/examples/hello.exe"),
        )
        .unwrap();
        (env, fs)
    }
    fn run(env: &mut ShellEnvironment, fs: &mut MemoryVolume, line: &str) -> (u32, String) {
        let mut out = CapturedOutput::default();
        ShellRuntime::new().execute_line(env, fs, &mut out, &mut NoopShellHost, line);
        (env.last_status(), out.text)
    }

    #[test]
    fn import_keeps_original_and_never_replaces_files_or_follows_aliased_destinations() {
        let (mut env, mut fs) = setup();
        let original = fs.file_version("/home/user/hello.exe").unwrap();
        let (status, out) = run(&mut env, &mut fs, "compat import hello.exe app.orbimg");
        assert_eq!(status, 0, "{out}");
        assert!(out.contains("ORBIMG"));
        let image = fs.file_version("/home/user/app.orbimg").unwrap();
        assert_eq!(
            orbita_compat::native::image::read(&image)
                .unwrap()
                .platform(),
            orbita_compat::Platform::Windows
        );
        assert!(
            run(&mut env, &mut fs, "compat inspect app.orbimg")
                .1
                .contains("Windows ABI")
        );
        fs.create_dir_all("/outside").unwrap();
        fs.create_symlink_path("/home/user/alias", "/outside")
            .unwrap();
        fs.create_symlink_path("/home/user/shortcut", "/home/user/hello.exe")
            .unwrap();
        for bad in [
            "compat import shortcut other.orbimg",
            "compat import hello.exe app.orbimg",
            "compat import hello.exe hello.exe",
            "compat import hello.exe /outside/app",
            "compat import hello.exe alias/app",
            "compat import app.orbimg copy",
            "compat import hello",
        ] {
            assert_ne!(run(&mut env, &mut fs, bad).0, 0, "{bad}");
        }
        assert!(fs.stat_path("/outside/app").is_err());
        assert_eq!(fs.file_version("/home/user/hello.exe").unwrap(), original);
        assert_eq!(fs.file_version("/home/user/app.orbimg").unwrap(), image);
    }

    #[test]
    fn source_linux_input_cannot_run_or_be_converted_by_a_shell_command() {
        let (mut env, mut fs) = setup();
        let raw = include_bytes!("../../../orbita-compat/tests/examples/hello.elf");
        fs.create_file_path("/home/user/source", raw).unwrap();
        for line in [
            "compat import source copy.orbimg",
            "compat inspect source",
            "compat run source",
        ] {
            assert_eq!(run(&mut env, &mut fs, line).0, 1, "{line}");
        }
        assert!(fs.stat_path("/home/user/copy.orbimg").is_err());
        assert_eq!(fs.read_file_path("/home/user/source").unwrap(), raw);
    }

    #[test]
    fn win32_dialog_is_reviewable_but_cannot_be_started_by_script() {
        let (mut env, mut fs) = setup();
        fs.replace_file_path(
            "/home/user/window.exe",
            include_bytes!("../../../orbita-compat/tests/examples/window.exe"),
        )
        .unwrap();
        let (code, info) = run(&mut env, &mut fs, "compat inspect window.exe");
        assert_eq!(code, 0);
        assert!(info.contains("requires compat open") && info.contains("MessageBoxW"));
        assert!(!info.contains("6 x 7"));
        let (code, text) = run(&mut env, &mut fs, "compat run window.exe");
        assert_eq!(code, 1);
        assert!(text.contains(Error::WindowRequired.describe(false)));
    }

    const WINDOW: &[u8] = include_bytes!("../../../orbita-compat/tests/examples/window.exe");

    #[test]
    fn an_interactive_win64_file_queues_one_owner_review_without_a_console() {
        let (mut env, mut fs) = setup();
        let path = "/home/user/Ask Me.EXE";
        fs.create_file_path(path, WINDOW).unwrap();
        let original = fs.file_version(path).unwrap();
        assert_ne!(run(&mut env, &mut fs, "run 'Ask Me.EXE'").0, 0);
        assert!(env.take_ui_action().is_none());
        env.enable_account_controls();
        for line in [
            "run 'Ask Me.EXE'",
            "run './Ask Me.EXE'",
            "'./Ask Me.EXE'",
            "'/home/user/Ask Me.EXE'",
        ] {
            let (status, text) = run(&mut env, &mut fs, line);
            assert_eq!(status, 0, "{line}: {text}");
            assert!(text.contains("review in Packages") && !text.contains("exited"));
            assert_eq!(env.take_ui_action(), Some(("compat".into(), vec![path.into()])));
            assert!(env.take_ui_action().is_none());
        }
        assert!(Arc::ptr_eq(&original, &fs.file_version(path).unwrap()));
        assert!(fs.stat_path("/home/user/Ask Me.orbimg").is_err());
        assert_eq!(run(&mut env, &mut fs, "run 'Ask Me.EXE'").0, 0);
        env.leave_account();
        assert!(env.take_ui_action().is_none());
    }

    #[test]
    fn windows_review_is_not_inherited_by_scripts_redirects_or_ambiguous_commands() {
        let (mut env, mut fs) = setup();
        env.enable_account_controls();
        env.set_var("APP", "ask.exe");
        fs.create_file_path("/home/user/ask.exe", WINDOW).unwrap();
        fs.create_file_path("/home/user/run.sh", b"run ask.exe\n").unwrap();
        for line in [
            "run ask.exe arg", "./ask.exe arg", "bg ask.exe", "APP=x run ask.exe",
            "run ask.exe < hello", "run ask.exe > out", "run ask.exe >> out",
            "run ask.exe | cat", "cat hello | run ask.exe", "echo ok; run ask.exe",
            "run ask.exe || echo error", "echo ok && ./ask.exe", "echo $(run ask.exe)",
            "run $APP", "run ../user/ask.exe", "sh run.sh", "./run.sh", "run hello.exe",
        ] {
            run(&mut env, &mut fs, line);
            assert!(env.take_ui_action().is_none(), "{line}");
        }
        ShellRuntime::new().execute_script_text(
            &mut env, &mut fs, &mut CapturedOutput::default(), &mut NoopShellHost, "run ask.exe",
        ).unwrap();
        assert!(env.take_ui_action().is_none());
        assert_eq!(run(&mut env, &mut fs, "run ask.exe").0, 0);
        assert!(env.take_ui_action().is_some());
    }

    #[test]
    fn desktop_review_rejects_aliases_private_data_and_ineligible_plans() {
        let (mut env, mut fs) = setup();
        env.enable_account_controls();
        for folder in ["/home/user/folder", "/home/user/.browser-engine", "/pkg"] {
            fs.create_dir_all(folder).unwrap();
            fs.create_file_path(&format!("{folder}/ask.exe"), WINDOW).unwrap();
        }
        fs.create_symlink_path("/home/user/file.exe", "folder/ask.exe").unwrap();
        fs.create_symlink_path("/home/user/link", "folder").unwrap();
        fs.create_file_path("/home/user/multi.exe", WINDOW).unwrap();
        fs.create_hard_link_path("/home/user/multi.exe", "/home/user/other.exe").unwrap();
        fs.create_file_path("/home/user/denied.exe", WINDOW).unwrap();
        fs.set_permissions_path("/home/user/denied.exe", orbita_fs::InodePermissions(0)).unwrap();
        fs.create_file_path("/home/user/invalid.exe", b"MZ").unwrap();
        fs.create_file_path("/home/user/ask.orbimg", WINDOW).unwrap();
        fs.create_file_path("/home/user/w32.exe",
            include_bytes!("../../../orbita-compat/tests/examples/window32.exe")).unwrap();
        for file in [
            "file.exe", "link/ask.exe", "multi.exe", "other.exe", "denied.exe",
            ".browser-engine/ask.exe", "/pkg/ask.exe", "invalid.exe", "ask.orbimg", "w32.exe",
        ] {
            let (status, _) = run(&mut env, &mut fs, &format!("run {file}"));
            assert_ne!(status, 0, "{file}");
            assert!(env.take_ui_action().is_none(), "{file}");
        }
    }

    #[test]
    fn compat_output_rechecks_epoch_target_inode_and_name_before_writing() {
        let (env, mut fs) = setup();
        let target = "/home/user/saved output";
        let line = "compat run hello > 'saved output'";
        let prepare = |fs: &MemoryVolume| {
            interactive_compat_job(fs, env.cwd(), line)
                .unwrap()
                .unwrap()
                .destination
                .unwrap()
        };
        for raw in [
            "compat run hello >> out",
            "compat run hello > out | cat",
            "compat run hello > a > b",
            "compat run hello > $X",
            "compat run hello > out; pwd",
        ] {
            assert!(
                interactive_compat_job(&fs, env.cwd(), raw).is_none(),
                "{raw}"
            )
        }
        assert!(
            interactive_compat_job(&fs, env.cwd(), "compat run hello > /system/out")
                .unwrap()
                .is_err()
        );
        let legacy = prepare(&fs);
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        assert_eq!(legacy.commit(&mut fs, "legacy"), Err(Error::Storage));
        let previous = prepare(&fs);
        fs.select_desktop_home(1001, [9; 16], false).unwrap();
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        assert_eq!(previous.commit(&mut fs, "previous"), Err(Error::Storage));
        let login = prepare(&fs);
        fs.leave_desktop_home();
        assert_eq!(login.commit(&mut fs, "stale"), Err(Error::Storage));
        assert!(fs.stat_path_nofollow(target).is_err());
        let fresh = prepare(&fs);
        fs.create_symlink_path(target, "/home/user/hello").unwrap();
        assert_eq!(fresh.commit(&mut fs, "link"), Err(Error::Storage));
        assert!(
            interactive_compat_job(&fs, env.cwd(), line)
                .unwrap()
                .is_err()
        );
        fs.remove_path(target).unwrap();
        let mut run = interactive_compat_job(&fs, env.cwd(), line)
            .unwrap()
            .unwrap();
        let mut out = run.task.run().unwrap();
        assert_eq!(out.code, 23);
        run.destination
            .take()
            .unwrap()
            .commit(&mut fs, &out.take_transcript())
            .unwrap();
        assert_eq!(fs.read_file_path(target).unwrap(), b"Hello from Linux\n");
        let overwrite = prepare(&fs);
        fs.replace_file_path(target, b"edited").unwrap();
        assert_eq!(overwrite.commit(&mut fs, "stale"), Err(Error::Storage));
        assert_eq!(fs.read_file_path(target).unwrap(), b"edited");
        let stale = prepare(&fs);
        let (_, mut fresh) = setup();
        assert_eq!(stale.commit(&mut fresh, "wrong disk"), Err(Error::Storage));
    }

    #[test]
    fn compat_interactive_snapshot_keeps_args_and_script_redirects_use_real_status() {
        let (mut env, mut fs) = setup();
        for line in [
            "compat inspect hello",
            "compat open hello",
            "compat run $X",
            "compat run hello | cat",
            "compat run hello > a",
            "compat run hello && echo x",
        ] {
            assert!(interactive_compat(&fs, env.cwd(), line).is_none(), "{line}")
        }
        let task = interactive_compat(&fs, env.cwd(), "compat run hello ' · Тест'")
            .unwrap()
            .unwrap();
        let (code, text) = run(&mut env, &mut fs, "compat inspect hello.exe");
        assert_eq!(code, 0);
        assert!(
            text.contains("Windows · PE32+")
                && text.contains("GetStdHandle")
                && text.contains("KERNEL32")
                && !text.contains("Hello from")
        );
        assert_eq!(run(&mut env, &mut fs, "compat run hello.exe > proof").0, 27);
        assert_eq!(
            run(&mut env, &mut fs, "cat proof").1.trim(),
            "Hello from Windows"
        );
        assert_eq!(run(&mut env, &mut fs, "F=hello; compat run $F").0, 23);
        fs.replace_file_path("/home/user/hello", b"changed")
            .unwrap();
        assert_eq!(task.run().unwrap().stdout, "Hello from Linux · Тест\n");
        assert_eq!(run(&mut env, &mut fs, "compat run hello").0, 1);
    }

    #[test]
    fn compat_explicit_input_is_a_literal_snapshot_not_an_argument() {
        let (env, mut fs) = setup();
        fs.replace_file_path("/home/user/two words", b"text")
            .unwrap();
        let task = interactive_compat(
            &fs,
            env.cwd(),
            "compat run --stdin 'two words' hello ' world'",
        )
        .unwrap()
        .unwrap();
        fs.replace_file_path("/home/user/two words", b"new")
            .unwrap();
        assert_eq!(task.run().unwrap().stdout, "Hello from Linux world\n");
        for line in [
            "compat run --stdin",
            "compat run --stdin hello",
            "compat run --stdin /etc/name hello",
            "compat run --stdin missing hello",
        ] {
            assert!(
                interactive_compat(&fs, env.cwd(), line).unwrap().is_err(),
                "{line}"
            )
        }
    }

    #[test]
    fn named_windows_input_requires_a_selected_regular_file() {
        let (env, mut fs) = setup();
        fs.replace_file_path("/home/user/two words.pc", b"Name: project")
            .unwrap();
        fs.create_symlink_path("/home/user/alias", "/home/user/two words.pc")
            .unwrap();
        let task = interactive_compat(
            &fs,
            env.cwd(),
            "compat run --input 'two words.pc' hello.exe",
        )
        .unwrap()
        .unwrap();
        assert_eq!(task.run().unwrap().code, 27);
        for line in [
            "compat run --input",
            "compat run --input file",
            "compat run --input missing hello.exe",
            "compat run --input alias hello.exe",
            "compat run --input /etc/name hello.exe",
            "compat run --input 'two words.pc' hello",
        ] {
            assert!(
                interactive_compat(&fs, env.cwd(), line).unwrap().is_err(),
                "{line}"
            );
        }
    }

    #[test]
    fn compat_open_only_queues_a_literal_review_in_graphical_sessions() {
        let (mut env, mut fs) = setup();
        assert_ne!(run(&mut env, &mut fs, "compat open hello").0, 0);
        env.enable_account_controls();
        for line in [
            "compat open ../hello",
            "compat open hello now",
            "compat hello.exe",
            "compat inspect /etc/f",
        ] {
            assert_ne!(run(&mut env, &mut fs, line).0, 0, "{line}")
        }
        assert!(env.take_ui_action().is_none());
        assert_eq!(run(&mut env, &mut fs, "compat open hello").0, 0);
        assert_eq!(
            env.take_ui_action(),
            Some(("compat".into(), vec!["/home/user/hello".into()]))
        );
        assert!(env.take_ui_action().is_none())
    }
}
