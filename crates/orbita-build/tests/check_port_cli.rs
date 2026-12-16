//! Verify the real host binary's validate-only entry point.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("orbita порт {} {stamp}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn run(&self, filename: &Path) -> Output {
        let missing_compiler = self.0.join("unused compiler");
        Command::new(env!("CARGO_BIN_EXE_orbita-build"))
            .current_dir(&self.0)
            .env("CC", &missing_compiler)
            .env("CXX", &missing_compiler)
            .arg("check-port")
            .arg(filename)
            .output()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn prints_selected_standard_without_compiling_or_creating_outputs() {
    for (language, extension, key, expected) in [
        ("c", "c", "", "c11"),
        ("c", "c", "standard=c23\r\n", "c23"),
        ("c++", "cpp", "", "c++17"),
        ("c++", "cpp", "standard=c++23\r\n", "c++23"),
    ] {
        let fixture = Fixture::new();
        let source = format!("файл с пробелом.{extension}");
        let extra = format!("ещё один.{extension}");
        let manifest = Path::new("проект с пробелом.orbport");
        fs::write(fixture.0.join(&source), b"#error not a compilable source").unwrap();
        fs::write(fixture.0.join(&extra), b"#error not a compilable source").unwrap();
        fs::write(fixture.0.join(manifest), format!(
            "format=1\r\nname=fixture\r\nlanguage={language}\r\nsource={source}\r\nsource-extra={extra}\r\nversion=2.3.4\r\ntarget=x86_64-orbita\r\nlicense=MIT\r\npermissions=none\r\n{key}"
        )).unwrap();
        let out = fixture.run(manifest);
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty());
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(stdout.contains(&format!("standard={expected} sources=2 version=2.3.4")));
        assert!(stdout.contains("validation only: no compiler or package output"));
        assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 3);
        assert!(!fixture.0.join("target").exists());
    }
}

#[test]
fn missing_source_has_error_code_and_original_line_without_output() {
    let fixture = Fixture::new();
    let manifest = Path::new("bad.orbport");
    fs::write(fixture.0.join(manifest),
        "format=1\nname=fixture\nlanguage=c\nsource=missing.c\nversion=1.2.3\ntarget=x86_64-orbita\nlicense=MIT\npermissions=none\n"
    ).unwrap();
    let out = fixture.run(manifest);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("line 4, source \"missing.c\"")
    );
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);
}

#[test]
fn resolves_sources_beside_manifest_and_preserves_existing_bytes() {
    let fixture = Fixture::new();
    let manifest = Path::new("вложенный проект/порт.orbport");
    let beside = Path::new("вложенный проект/под каталог/исходник.c");
    let in_cwd = Path::new("под каталог/исходник.c");
    let payload = b"#error not built\r\n";
    let input = concat!(
        "format=1\r\nname=fixture\r\nlanguage=c\r\n",
        "source=под каталог/исходник.c\r\nversion=1.2.3\r\n",
        "target=x86_64-orbita\r\nlicense=MIT\r\npermissions=none\r\n"
    ).as_bytes();
    let existing = fixture.0.join("target/fixture.orbpkg");
    fs::create_dir_all(fixture.0.join(beside.parent().unwrap())).unwrap();
    fs::create_dir_all(fixture.0.join(in_cwd.parent().unwrap())).unwrap();
    fs::create_dir_all(existing.parent().unwrap()).unwrap();
    fs::write(fixture.0.join(manifest), input).unwrap();
    fs::write(fixture.0.join(beside), payload).unwrap();
    fs::write(fixture.0.join(in_cwd), b"wrong directory\r\n").unwrap();
    fs::write(&existing, b"existing output\r\n").unwrap();

    let out = fixture.run(manifest);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty());
    assert!(String::from_utf8(out.stdout).unwrap().contains("sources=1"));
    assert_eq!(fs::read(fixture.0.join(manifest)).unwrap(), input);
    assert_eq!(fs::read(fixture.0.join(beside)).unwrap(), payload);
    assert_eq!(fs::read(&existing).unwrap(), b"existing output\r\n");

    fs::remove_file(fixture.0.join(beside)).unwrap();
    let out = fixture.run(manifest);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8(out.stderr).unwrap().contains("line 4"));
    assert_eq!(fs::read(fixture.0.join(in_cwd)).unwrap(), b"wrong directory\r\n");
    assert_eq!(fs::read(&existing).unwrap(), b"existing output\r\n");
}
