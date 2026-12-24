//! A synchronous script builtin for small, already compiled modules.
//! The interactive compiler and live instances live in the GUI session.
use super::*;
use orbita_modules::{BINARY_LIMIT, FOLDER, evaluate_binary, identifier};

pub(super) fn evaluate(fs: &MemoryVolume, args: &[String]) -> CommandResult {
    let usage = || CommandResult::err("module eval <name> [i32]", None);
    let (name, argument) = match args {
        [name] => (name, 0),
        [name, arg] => match arg.parse::<i32>() {
            Ok(n) => (name, n),
            Err(_) => return usage(),
        },
        _ => return usage(),
    };
    if !identifier(name) {
        return usage();
    }
    let path = format!("{FOLDER}/{name}.wasm");
    let missing = || CommandResult::err("module: cannot read .wasm", None);
    let Ok(meta) = fs.metadata_literal_file(&path) else {
        return missing();
    };
    if meta.size_bytes > BINARY_LIMIT as u64 {
        return CommandResult::err("module: file too large", None);
    }
    let Ok(bytes) = fs.regular_file_range(meta.inode, 0, BINARY_LIMIT) else {
        return missing();
    };
    if bytes.len() as u64 != meta.size_bytes {
        return missing();
    }
    match evaluate_binary(bytes, argument) {
        Ok(output) => CommandResult::ok(format!("{output}\n"), None),
        Err(error) => CommandResult::err(&format!("module: {error}"), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::task::Poll;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};
    use orbita_modules::Assembler;

    fn compile(wat: &str) -> Vec<u8> {
        let mut work = Assembler::start(wat).unwrap();
        loop {
            if let Poll::Ready(bytes) = work.step() {
                return bytes.unwrap();
            }
        }
    }

    #[test]
    fn module_eval_scripts_use_the_compiled_file_and_fail_closed() {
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
        fs.create_dir_all(FOLDER).unwrap();
        let path = format!("{FOLDER}/offset.wasm");
        let code = compile(
            r#"(module (func (export "run") (param i32) (result i32)
                             local.get 0 i32.const 4 i32.add))"#,
        );
        fs.replace_file_path(&path, &code).unwrap();
        fs.create_symlink_path(&format!("{FOLDER}/alias.wasm"), "offset.wasm")
            .unwrap();
        fs.replace_file_path(
            &format!("{FOLDER}/loop.wasm"),
            &compile(
                r#"(module (func (export "run") (param i32) (result i32)
                          (loop br 0) unreachable))"#,
            ),
        )
        .unwrap();
        fs.replace_file_path(&format!("{FOLDER}/unknown.wasm"), b"no")
            .unwrap();
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "gpu", "1M", "80x25", 1));
        env.set_cwd("/home/user");
        for (line, success, expected) in [
            ("F=offset; module eval $F -5 > proof; cat proof", true, "-1"),
            ("module eval offset | cat", true, "4"),
            ("module eval offset 2147483648", false, "module eval"),
            ("module eval alias", false, "cannot read"),
            ("module eval ./offset 1", false, "module eval"),
            ("module eval unknown", false, "invalid"),
            ("module eval loop", false, "budget"),
        ] {
            let mut output = CapturedOutput::default();
            ShellRuntime::new().execute_line(
                &mut env,
                &mut fs,
                &mut output,
                &mut NoopShellHost,
                line,
            );
            assert_eq!(env.last_status() == 0, success, "{line}: {}", output.text);
            assert!(output.text.contains(expected), "{line}: {}", output.text);
        }
    }
}
