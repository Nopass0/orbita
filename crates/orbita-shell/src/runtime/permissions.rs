//! Ordinary file modes under the signed-in user's home. Use the same
//! owner, directory traversal and ACL rules as native desktop processes.
use super::*;
use orbita_fs::{AccessRequest, DesktopFiles};

fn mode(expression: &str, old: u16) -> Option<u16> {
    let base = old & 0o777;
    Some(match expression {
        "u+x" => base | 0o100,
        "u-x" => base & !0o100,
        "+x" | "a+x" => base | 0o111,
        "-x" | "a-x" => base & !0o111,
        _ => {
            let digits = if expression.len() == 4 {
                expression.strip_prefix('0')?
            } else {
                expression
            };
            if digits.len() != 3 || !digits.bytes().all(|c| (b'0'..=b'7').contains(&c)) {
                return None;
            }
            u16::from_str_radix(digits, 8).ok()?
        }
    })
}

pub(super) fn command(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    args: &[String],
) -> CommandResult {
    let [expr, name] = args else {
        return CommandResult::err("usage: chmod MODE FILE", None);
    };
    if name.is_empty() || name.ends_with('/') || mode(expr, 0).is_none() {
        return CommandResult::err("chmod: invalid file or mode", None);
    }
    let path = resolve_path(env.cwd(), name);
    let mut update = || -> Result<(), FsError> {
        let mut home = DesktopFiles::bind(fs, env.login_uid().unwrap_or(1000))?;
        // An owner may restore permission even on a mode-000 file. No
        // contents are read, created or truncated by this operation.
        let handle = home.open(&path, AccessRequest::NONE, None, false, false, false)?;
        let current = home.stat(handle)?;
        if !current.is_file() {
            return Err(FsError::IsDirectory);
        }
        let bits = mode(expr, current.permissions.0).ok_or(FsError::PermissionDenied)?;
        home.chmod(handle, bits)
    };
    match update() {
        Ok(()) => CommandResult::ok(String::new(), None),
        Err(error) => CommandResult::err(&format!("chmod: {path}: {error:?}"), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell() -> (ShellEnvironment, MemoryVolume) {
        let mut fs = super::super::file_command_tests::volume();
        fs.create_dir_all("/home/user/work").unwrap();
        fs.replace_file_path("/home/user/work/a b", b"unchanged")
            .unwrap();
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "test", "1M", "80x25", 1));
        env.set_cwd("/home/user/work");
        (env, fs)
    }

    fn run(env: &mut ShellEnvironment, fs: &mut MemoryVolume, line: &str) -> u32 {
        let mut out = CapturedOutput::default();
        ShellRuntime::new().execute_line(env, fs, &mut out, &mut NoopShellHost, line);
        env.last_status()
    }

    #[test]
    fn owner_can_revoke_and_reinstate_execute_on_the_same_version() {
        let (mut env, mut fs) = shell();
        let path = "/home/user/work/a b";
        let version = fs.file_version(path).unwrap();
        for (arg, bits) in [
            ("u+x", 0o744),
            ("u-x", 0o644),
            ("+x", 0o755),
            ("a-x", 0o644),
            ("000", 0),
            ("0700", 0o700),
            ("-x", 0o600),
            ("a+x", 0o711),
        ] {
            assert_eq!(
                run(&mut env, &mut fs, &format!("chmod {arg} \"./a b\"")),
                0,
                "{arg}"
            );
            let m = fs.stat_path(path).unwrap();
            assert_eq!(m.permissions.0, bits);
            assert_eq!(m.mode.0 & 0o777, u32::from(bits));
            assert!(Arc::ptr_eq(&version, &fs.file_version(path).unwrap()));
        }
    }

    #[test]
    fn no_special_bits_new_files_directories_or_foreign_trees() {
        let (mut env, mut fs) = shell();
        let path = "/home/user/work/a b";
        for arg in [
            "4700", "01777", "0788", "7777", "g+x", "755x", "7", "u+rwx", "-R",
        ] {
            assert_ne!(run(&mut env, &mut fs, &format!("chmod {arg} \"a b\"")), 0);
        }
        for line in [
            "chmod",
            "chmod 700",
            "chmod 700 .",
            "chmod 700 /work",
            "chmod 700 missing",
            "chmod 700 \"a b/\"",
            "chmod 700 a b",
        ] {
            assert_ne!(run(&mut env, &mut fs, line), 0, "{line}");
        }
        assert!(fs.stat_path("/home/user/work/missing").is_err());
        assert_eq!(fs.stat_path(path).unwrap().permissions.0, 0o644);
    }

    #[test]
    fn mode_is_limited_to_nine_ordinary_bits() {
        for n in 0..=0o777 {
            assert_eq!(mode(&format!("{n:03o}"), 0), Some(n));
            assert_eq!(mode(&format!("0{n:03o}"), 0), Some(n));
        }
    }
}
