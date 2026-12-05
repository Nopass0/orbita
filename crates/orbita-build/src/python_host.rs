//! Discover an existing Python 3 interpreter for the Rust sysroot helper.

use std::{env, ffi::{OsStr, OsString}, process::{Command, Output}};

/// Prefer an explicit executable path; on Windows try an installed launcher
/// runtime before PATH aliases. Returns a ready-to-extend command or a
/// diagnostic without starting a package build.
///
/// `PYTHON` is an executable name or path, not a command line.
pub(super) fn command() -> Result<Command, &'static str> {
    let windows = cfg!(windows);
    let (exe, args) = select(
        env::var_os("PYTHON"),
        windows,
        |exe, args| {
            let output = invocation(exe, args, windows).arg("--version").output();
            output.is_ok_and(|out| has_version(&out))
        },
        || {
            let output = invocation(OsStr::new("py"), &["-0"], windows).output();
            output.is_ok_and(|out| out.status.success()
                && [&out.stdout[..], &out.stderr[..]].iter().any(|bytes| launcher_lists_python3(bytes)))
        },
    )?;
    Ok(invocation(&exe, args, windows))
}

fn invocation(exe: &OsStr, args: &[&str], windows: bool) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    if windows {
        // Scope to this child; never change the caller's settings.
        cmd.env("PYTHON_MANAGER_AUTOMATIC_INSTALL", "false");
    }
    cmd
}

fn has_version(out: &Output) -> bool {
    out.status.success() && [&out.stdout[..], &out.stderr[..]].iter().any(|bytes| {
        String::from_utf8_lossy(bytes).lines().any(|line| line.trim_start().starts_with("Python 3."))
    })
}

fn launcher_lists_python3(bytes: &[u8]) -> bool {
    // Both the legacy launcher and its replacement expose this ASCII tag.
    // No paths are read/split, so names with spaces and Unicode are preserved.
    String::from_utf8_lossy(bytes).lines().any(|line| {
        let tag = line.split_whitespace().next().unwrap_or_default();
        tag == "-3" || tag.starts_with("-3.") || tag.starts_with("-V:3.")
            || tag.starts_with("-V:PythonCore/3.")
    })
}

fn select(
    explicit: Option<OsString>,
    windows: bool,
    mut usable: impl FnMut(&OsStr, &[&str]) -> bool,
    launcher_exists: impl FnOnce() -> bool,
) -> Result<(OsString, &'static [&'static str]), &'static str> {
    if let Some(exe) = explicit {
        return if usable(&exe, &[]) {
            Ok((exe, &[]))
        } else {
            Err("PYTHON does not point to a usable Python 3 executable. Set it to the full path to python.exe or python3.")
        };
    }
    if windows && launcher_exists() && usable(OsStr::new("py"), &["-3"]) {
        return Ok(("py".into(), &["-3"]));
    }
    for &exe in if windows { &["python", "python3"][..] } else { &["python3"][..] } {
        if usable(OsStr::new(exe), &[]) {
            return Ok((exe.into(), &[]));
        }
    }
    Err(if windows {
        "Python 3 is required for pack-std. Install it or set PYTHON to the full path to python.exe. The Microsoft Store shortcut is not an interpreter."
    } else {
        "Python 3 is required for pack-std. Install python3 or set PYTHON to its executable path."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_path_keeps_spaces_and_does_not_probe_the_launcher() {
        let path = OsString::from(r"C:\Program Files\Python\python.exe");
        let got = select(Some(path.clone()), true, |exe, args| exe == path && args.is_empty(), || {
            panic!("explicit override must win")
        });
        assert_eq!(got, Ok((path, &[][..])));
    }

    #[test]
    fn bad_override_fails_before_fallback() {
        let result = select(Some("missing".into()), true, |exe, _| {
            assert_eq!(exe, "missing");
            false
        }, || panic!("explicit override must fail"));
        assert!(result.unwrap_err().starts_with("PYTHON"));
    }

    #[test]
    fn windows_can_use_the_launcher_without_touching_the_store_alias() {
        let got = select(None, true, |exe, args| {
            assert_eq!(exe, "py");
            assert_eq!(args, ["-3"]);
            true
        }, || true);
        assert_eq!(got, Ok(("py".into(), &["-3"][..])));
    }

    #[test]
    fn missing_launcher_uses_path_or_reports_both_missing() {
        let mut attempted = Vec::new();
        let got = select(None, true, |exe, _| {
            attempted.push(exe.to_owned());
            exe == "python3"
        }, || false);
        assert_eq!(got, Ok(("python3".into(), &[][..])));
        assert_eq!(attempted, ["python", "python3"]);
        assert!(select(None, true, |_, _| false, || false).unwrap_err().contains("Microsoft Store"));
    }

    #[test]
    fn recognizes_installed_tags_without_interpreting_paths() {
        assert!(launcher_lists_python3(b" -V:3.13 * C:\\Program Files\\python.exe\r\n"));
        assert!(launcher_lists_python3(b" -3.11-64 C:\\Python311\\python.exe\r\n"));
        assert!(launcher_lists_python3(b" -V:PythonCore/3.14 C:\\Python314\\python.exe\r\n"));
        assert!(!launcher_lists_python3(b"No installed pythons found!\r\n"));
        assert!(!launcher_lists_python3(b" -V:2.7 C:\\Python27\\python.exe\r\n"));
    }
}
