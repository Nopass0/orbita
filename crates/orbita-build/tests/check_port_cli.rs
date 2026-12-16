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
        self.with_flags(filename, &[])
    }

    fn with_flags(&self, filename: &Path, flags: &[&str]) -> Output {
        self.invoke("check-port", filename, flags)
    }

    fn invoke(&self, verb: &str, filename: &Path, flags: &[&str]) -> Output {
        let missing_compiler = self.0.join("unused compiler");
        Command::new(env!("CARGO_BIN_EXE_orbita-build"))
            .current_dir(&self.0)
            .env("CC", &missing_compiler)
            .env("CXX", &missing_compiler)
            .arg(verb)
            .arg(filename)
            .args(flags)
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

#[test]
fn json_reports_metadata_without_paths_or_build_outputs() {
    let fixture = Fixture::new();
    let manifest = Path::new("порт.orbport");
    let source = fixture.0.join("код с пробелом.cpp");
    let input = concat!(
        "format=1\r\nname=fixture\r\nlanguage=c++\r\n",
        "source=код с пробелом.cpp\r\nversion=2.3.4\r\n",
        "target=x86_64-orbita\r\nlicense=GPL-2.0+\r\npermissions=none\r\nstandard=c++23\r\n"
    ).as_bytes();
    fs::write(fixture.0.join(manifest), input).unwrap();
    fs::write(&source, b"#error not compiled\r\n").unwrap();
    let valid = fixture.with_flags(manifest, &["--json"]);
    assert!(valid.status.success(), "{valid:?}");
    assert!(valid.stderr.is_empty());
    assert_eq!(
        String::from_utf8(valid.stdout).unwrap().lines().collect::<Vec<_>>(),
        [concat!(
            r#"{"schema":1,"validation_only":true,"name":"fixture","target":"x86_64-orbita","#,
            r#""language":"c++","standard":"c++23","sources":1,"version":"2.3.4","license":"GPL-2.0+"}"#,
        )],
    );
    assert_eq!(fs::read(&source).unwrap(), b"#error not compiled\r\n");
    assert_eq!(fs::read(fixture.0.join(manifest)).unwrap(), input);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 2);

    for flags in [&["--unknown"][..], &["--json", "--json"][..]] {
        let invalid = fixture.with_flags(manifest, flags);
        assert_eq!(invalid.status.code(), Some(2));
        assert!(invalid.stdout.is_empty());
        assert!(String::from_utf8(invalid.stderr).unwrap().contains("usage:"));
    }
    fs::remove_file(&source).unwrap();
    let invalid = fixture.with_flags(manifest, &["--json"]);
    assert_eq!(invalid.status.code(), Some(2));
    assert!(invalid.stdout.is_empty());
    assert!(String::from_utf8(invalid.stderr).unwrap().contains("line 4"));
    assert!(!fixture.0.join("target").exists());
}

#[test]
fn json_standard_matrix_counts_eight_sources_and_rejects_ninth() {
    for (language, extension, key, standard) in [
        ("c", "c", "", "c11"),
        ("c", "c", "standard=c23\r\n", "c23"),
        ("c++", "cpp", "", "c++17"),
        ("c++", "cpp", "standard=c++23\r\n", "c++23"),
    ] {
        let fixture = Fixture::new();
        let directory = fixture.0.join("исходники");
        fs::create_dir(&directory).unwrap();
        let manifest = Path::new("проверка.orbport");
        let mut input = format!(
            "format=1\r\nname=fixture\r\nlanguage={language}\r\nsource=исходники/файл 0.{extension}\r\n\
             version=2.3.4\r\ntarget=x86_64-orbita\r\nlicense=MIT\r\npermissions=none\r\n{key}"
        );
        // The ninth file exists as well: only the manifest's count changes.
        for index in 0..=8 {
            fs::write(directory.join(format!("файл {index}.{extension}")), b"#error no build\r\n").unwrap();
            if (1..=7).contains(&index) {
                input.push_str(&format!("source-extra=исходники/файл {index}.{extension}\r\n"));
            }
        }
        let existing = fixture.0.join("fixture.orbpkg");
        fs::write(&existing, b"existing output\r\n").unwrap();
        fs::write(fixture.0.join(manifest), &input).unwrap();
        let valid = fixture.with_flags(manifest, &["--json"]);
        assert!(valid.status.success(), "{valid:?}");
        assert!(valid.stderr.is_empty());
        let expected = format!(concat!(
            "{{\"schema\":1,\"validation_only\":true,\"name\":\"fixture\",\"target\":\"x86_64-orbita\",",
            "\"language\":\"{}\",\"standard\":\"{}\",\"sources\":8,\"version\":\"2.3.4\",\"license\":\"MIT\"}}",
        ), language, standard);
        assert_eq!(String::from_utf8(valid.stdout).unwrap().lines().collect::<Vec<_>>(), [expected]);
        assert_eq!(fs::read(fixture.0.join(manifest)).unwrap(), input.as_bytes());

        input.push_str(&format!("source-extra=исходники/файл 8.{extension}\r\n"));
        fs::write(fixture.0.join(manifest), &input).unwrap();
        let rejected = fixture.with_flags(manifest, &["--json"]);
        assert_eq!(rejected.status.code(), Some(2));
        assert!(rejected.stdout.is_empty());
        assert!(!rejected.stderr.is_empty());
        assert_eq!(fs::read(fixture.0.join(manifest)).unwrap(), input.as_bytes());
        assert_eq!(fs::read(&existing).unwrap(), b"existing output\r\n");
        assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 3);
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 9);
        assert!(!fixture.0.join("target").exists());
    }
}

#[test]
fn late_extra_source_errors_match_between_validation_and_packaging() {
    let fixture = Fixture::new();
    let project = fixture.0.join("проект с файлами");
    let source_dir = project.join("исходники");
    fs::create_dir_all(&source_dir).unwrap();
    let manifest = Path::new("проект с файлами/проверка.orbport");
    let source = b"#error validation must not compile\r\n";
    for name in ["главный.cc", "второй.cxx", "другой язык.c"] {
        fs::write(source_dir.join(name), source).unwrap();
    }
    fs::create_dir(source_dir.join("папка.cpp")).unwrap();
    let old = fixture.0.join("target/orbita-pkg/fixture.orbpkg");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, b"existing package\r\n\0").unwrap();
    let header = concat!(
        "format=1\r\nname=fixture\r\nlanguage=c++\r\n",
        "source=исходники/главный.cc\r\nversion=2.3.4\r\n",
        "target=x86_64-orbita\r\nlicense=MIT\r\npermissions=none\r\n",
        "standard=c++23\r\n",
    );
    let valid = format!("{header}source-extra=исходники/второй.cxx\r\n");
    fs::write(fixture.0.join(manifest), &valid).unwrap();
    let checked = fixture.with_flags(manifest, &["--json"]);
    assert!(checked.status.success(), "{checked:?}");
    assert!(checked.stderr.is_empty());
    let json = String::from_utf8(checked.stdout).unwrap();
    assert!(json.contains(r#""standard":"c++23","sources":2"#));
    assert!(!json.contains("исходники"));

    for (filename, reason) in [
        ("другой язык.c", "declared language extension"),
        ("папка.cpp", "is not regular"),
    ] {
        let mut invalid = valid.clone();
        // No final line break: verify the diagnostic still points to line 11.
        invalid.push_str(&format!("source-extra=исходники/{filename}"));
        fs::write(fixture.0.join(manifest), &invalid).unwrap();
        let mut errors = Vec::new();
        for (verb, flags) in [
            ("check-port", &["--json"][..]),
            ("pack-port", &[][..]),
        ] {
            let failed = fixture.invoke(verb, manifest, flags);
            assert_eq!(failed.status.code(), Some(2), "{failed:?}");
            assert!(failed.stdout.is_empty(), "{failed:?}");
            let err = String::from_utf8(failed.stderr).unwrap();
            let detail = format!("line 11, source \"исходники/{filename}\":");
            let diagnostic = err.split_once(&detail).unwrap_or_else(|| panic!("{err}")).1;
            assert!(diagnostic.contains(reason), "{err}");
            errors.push(diagnostic.trim().to_owned());
            assert_eq!(fs::read(fixture.0.join(manifest)).unwrap(), invalid.as_bytes());
            assert_eq!(fs::read(&old).unwrap(), b"existing package\r\n\0");
            assert_eq!(fs::read_dir(old.parent().unwrap()).unwrap().count(), 1);
        }
        assert_eq!(errors[0], errors[1]);
    }
    for name in ["главный.cc", "второй.cxx", "другой язык.c"] {
        assert_eq!(fs::read(source_dir.join(name)).unwrap(), source);
    }
    assert!(!fixture.0.join("target/orbita-build").exists());
}
