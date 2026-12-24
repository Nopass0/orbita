//! Explicit console compatibility commands. File association only opens a
//! review. A literal `compat run` opts in to a text-only interpreter.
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
        ("--stdin", _) => Err(Error::Arguments),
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

pub(super) fn command(
    env: &mut ShellEnvironment,
    fs: &MemoryVolume,
    args: &[String],
) -> CommandResult {
    let usage = || {
        CommandResult::err(
            "compat inspect FILE | compat open FILE | compat run [--stdin INPUT] FILE [args]",
            None,
        )
    };
    let [verb, file, tail @ ..] = args else {
        return usage();
    };
    match verb.as_str() {
        "open" if tail.is_empty() => {
            let path = resolve_path(env.cwd(), file);
            if !orbita_compat::user_path(&path) {
                return CommandResult::err(Error::Storage.describe(false), None);
            }
            match env.request_ui("compat", &[path]) {
                Ok(()) => CommandResult::ok(String::from("compat: review in Packages"), None),
                Err(e) => CommandResult::err(e, None),
            }
        }
        "inspect" if tail.is_empty() => {
            let info = match prepare(fs, env.cwd(), file, tail).and_then(|t| t.inspect()) {
                Ok(v) => v,
                Err(e) => return CommandResult::err(&e.diagnostic(false), None),
            };
            let mut lines = vec![
                format!("{} · x86-64", info.platform.title()),
                format!(
                    "file {} B, mapped {} B in {} regions",
                    info.size, info.mapped, info.regions
                ),
                format!("interface {}", info.interface),
                String::from("console only, signature unverified, no files or network"),
            ];
            if !info.imports.is_empty() {
                lines.push(format!("imports {}", info.imports.join(", ")))
            }
            CommandResult::ok(lines.join("\n"), None)
        }
        "run" => match prepare_run(fs, env.cwd(), file, tail).and_then(Task::run_inline) {
            Ok(output) => {
                let mut text = output.stdout;
                if !output.stderr.is_empty() {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n')
                    }
                    text.push_str(&output.stderr)
                }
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
            include_bytes!("../../../orbita-compat/tests/examples/hello.elf"),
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
