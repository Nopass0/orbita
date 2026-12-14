//! Shared by the native host runner and the Orbita std-demo package.
use std::{
    env,
    path::Path,
    process::{self, Command, Stdio},
};

pub fn verify(program: &Path, dir: &Path) {
    let pid = process::id();
    let cwd = env::current_dir().unwrap();
    assert_ne!(pid, 0);
    #[cfg(any(windows, target_os = "orbita"))]
    assert_eq!(
        Command::new(program)
            .arg("--min-exit")
            .status()
            .unwrap()
            .code(),
        Some(i32::MIN)
    );
    let mut child = Command::new(program).arg("--probe").spawn().unwrap();
    assert_ne!(child.id(), 0);
    assert_ne!(child.id(), pid);
    assert_eq!(child.wait().unwrap().code(), Some(37));
    assert_eq!(child.try_wait().unwrap().unwrap().code(), Some(37));
    assert_eq!(child.wait().unwrap().code(), Some(37));

    // SAFETY: both runners call this before starting any threads.
    let key = "ORBITA_CHILD_TEST";
    let previous = env::var_os(key);
    unsafe { env::set_var(key, "inherited") };
    let mut inspect = Command::new(program);
    inspect.args(["--inspect", "", "a b", ""]).current_dir(dir);
    for expected in ["inherited", "override", "absent", "cleared"] {
        match expected {
            "override" => {
                inspect.env(key, expected);
            }
            "absent" => {
                inspect.env_remove(key);
            }
            "cleared" => {
                inspect.env_clear().env("CHECK_CLEAR", "1");
            }
            _ => {}
        }
        let out = inspect.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            out.stdout,
            format!("{}|{expected}", dir.display()).as_bytes()
        );
        assert!(out.stderr.is_empty());
    }
    assert_eq!(env::var(key).unwrap(), "inherited");
    unsafe {
        match previous {
            Some(value) => env::set_var(key, value),
            None => env::remove_var(key),
        }
    }
    assert_eq!(env::current_dir().unwrap(), cwd);
    assert_eq!(process::id(), pid);
    let mut emit = Command::new(program);
    emit.arg("--emit");
    let out = emit.output().unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout, b"out\0\xff");
    assert_eq!(out.stderr, b"err\0\xfe");
    emit.stdout(Stdio::null());
    for _ in 0..2 {
        let out = emit.output().unwrap();
        assert!(out.status.success());
        assert!(out.stdout.is_empty());
        assert_eq!(out.stderr, b"err\0\xfe");
    }
    assert!(Command::new(program).arg("bad\0arg").status().is_err());
    assert!(
        Command::new(program)
            .current_dir(dir.join("orbita-missing-cwd"))
            .status()
            .is_err()
    );
    println!("upstream std: child pid, cwd, environment and separate output passed");
}
