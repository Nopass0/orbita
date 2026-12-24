//! Explicit Java command. A direct terminal invocation prepares an isolated
//! owned task. Scripts and pipes use a smaller synchronous execution budget.
use super::*;
use orbita_jvm::{Error, Format, Task, storage};

fn prepare(fs: &MemoryVolume, cwd: &str, args: &[String]) -> Result<Task, Error> {
    let (format, file, tail) = match args {
        [verb, file, tail @ ..] if verb == "-jar" => (Format::Jar, file, tail),
        [file, tail @ ..] if !file.starts_with('-') => (Format::Class, file, tail),
        _ => return Err(Error::Arguments),
    };
    if !format.accepts(file) {
        return Err(Error::Arguments);
    }
    let path = resolve_path(cwd, file);
    storage::snapshot(fs, format, &path, tail)
}

/// Recognize only a standalone Java command with literal arguments. Variable
/// expansion, assignments, pipelines, substitutions and redirections remain
/// with the normal shell. No Java bytecode is executed here.
pub fn interactive_java(fs: &MemoryVolume, cwd: &str, line: &str) -> Option<Result<Task, Error>> {
    if !line.starts_with("java ") || line.contains(['$', '`']) {
        return None;
    }
    let script = ShellParser::new().parse_script(line).ok()?;
    let [pipeline] = script.pipelines.as_slice() else {
        return None;
    };
    let [command] = pipeline.commands.as_slice() else {
        return None;
    };
    if command.name.as_ref()?.word != "java"
        || !command.assignments.is_empty()
        || !command.redirects.is_empty()
    {
        return None;
    }
    let args = command
        .args
        .iter()
        .map(|s| s.word.clone())
        .collect::<Vec<_>>();
    if matches!(&args[..],[v] if matches!(v.as_str(),"-version"|"--version")) {
        return None;
    }
    Some(prepare(fs, cwd, &args))
}

pub(super) fn command(env: &ShellEnvironment, fs: &MemoryVolume, args: &[String]) -> CommandResult {
    if matches!(args,[v] if matches!(v.as_str(),"-version"|"--version")) {
        return CommandResult::ok(String::from(orbita_jvm::VERSION), None);
    }
    match prepare(fs, env.cwd(), args).and_then(Task::run_inline) {
        Ok(output) => CommandResult::ok(output.text, None),
        Err(error) => CommandResult::err(error.describe(false), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

    #[test]
    fn java_terminal_queue_preserves_scripts_redirects_and_clipboard_quotes() {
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
        let cwd = "/home/user";
        fs.create_dir_all(cwd).unwrap();
        let class = include_bytes!("../../../orbita-jvm/tests/examples/Sum.class");
        let jar = include_bytes!("../../../orbita-jvm/tests/examples/orbit.jar");
        fs.replace_file_path("/home/user/sum.class", class).unwrap();
        fs.replace_file_path("/home/user/orbit.jar", jar).unwrap();
        let task = interactive_java(&fs, cwd, "java sum.class 'Проверка суммы'")
            .unwrap()
            .unwrap();
        fs.replace_file_path("/home/user/sum.class", b"changed")
            .unwrap();
        assert_eq!(task.run().unwrap().text, "Проверка суммы = 31\n");
        for line in [
            "java -version",
            "java -jar $F",
            "java -jar orbit.jar > result",
            "java -jar orbit.jar && echo ok",
            "java sum.class | cat",
            "java sum.class; echo ok",
        ] {
            assert!(interactive_java(&fs, cwd, line).is_none(), "{line}")
        }
        assert!(matches!(
            interactive_java(&fs, cwd, "java ../outside.class"),
            Some(Err(Error::Storage))
        ));
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "gpu", "1M", "80x25", 1));
        env.set_cwd(cwd);
        let mut output = CapturedOutput::default();
        ShellRuntime::new().execute_line(
            &mut env,
            &mut fs,
            &mut output,
            &mut NoopShellHost,
            "F=orbit.jar; java -jar $F 20 > proof; cat proof",
        );
        assert_eq!(env.last_status(), 0);
        assert_eq!(output.text.trim(), "F(20) = 6765");
        ShellRuntime::new().execute_line(
            &mut env,
            &mut fs,
            &mut output,
            &mut NoopShellHost,
            "java -jar orbit.jar bad",
        );
        assert_ne!(env.last_status(), 0);
    }
}
