//! Bounded declarative v1 source manifests. No commands or inherited permissions.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const MAX_BYTES: usize = 4096;
const MAX_SOURCES: usize = 8;
const KEYS: [&str; 9] = [
    "format",
    "name",
    "language",
    "source",
    "version",
    "target",
    "license",
    "permissions",
    "standard",
];

/// Freestanding compiler selected by a validated source manifest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Language {
    C,
    Cpp,
}

/// A manifest accepted by a bounded freestanding backend.
#[derive(Debug)]
pub(super) struct PortManifest {
    pub name: String,
    pub sources: Vec<PathBuf>,
    pub language: Language,
    pub version: String,
    /// Declared source license identifier; not a compatibility or legal check.
    pub license: String,
    pub modern_standard: bool,
    pub setuid: Option<u32>,
    pub setgid: Option<u32>,
    pub caps: Option<u64>,
    pub caps_inheritable: Option<u64>,
    pub caps_effective: bool,
    pub auto_run: Option<bool>,
}

impl PortManifest {
    /// A fixture may decline boot autorun; a standalone port cannot enable it.
    pub(super) fn autorun_for(&self, fixture_autorun: bool) -> bool {
        fixture_autorun && self.auto_run.unwrap_or(true)
    }
}

/// An invalid manifest is a user input error, not a failed compiler job.
fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

/// An assignment on its original one-based line, before source resolution.
#[derive(Clone, Copy)]
struct Field<'a> {
    value: &'a str,
    line: usize,
}

impl Field<'_> {
    fn error(self, key: &str, message: &str) -> io::Error {
        invalid(format!("line {}, {key}: {message}", self.line))
    }
}

/// Parses a bounded UTF-8 manifest without opening its source.
/// Only the whitelisted language standard is optional here.
fn parse(text: &str) -> io::Result<(&str, &str, Language, bool, &str, &str)> {
    if text.len() > MAX_BYTES {
        return Err(invalid("manifest exceeds 4096 bytes"));
    }
    let mut values = [None; KEYS.len()];
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| invalid(format!("line {}: expected key=value", i + 1)))?;
        let key = key.trim();
        let j = KEYS
            .iter()
            .position(|&valid| valid == key)
            .ok_or_else(|| invalid(format!("line {}: unknown key", i + 1)))?;
        if values[j].replace(Field { value: value.trim(), line: i + 1 }).is_some() {
            return Err(invalid(format!("line {}: repeated key {key}", i + 1)));
        }
    }
    if let Some(i) = values[..8].iter().position(Option::is_none) {
        return Err(invalid(format!("missing {}", KEYS[i])));
    }
    let [
        format,
        name,
        language,
        source,
        version,
        target,
        license,
        permissions,
        standard,
    ] = values;
    let (format, name, language, source, version, target, license, permissions) = (
        format.unwrap(), name.unwrap(), language.unwrap(), source.unwrap(), version.unwrap(),
        target.unwrap(), license.unwrap(), permissions.unwrap(),
    );
    if format.value != "1" {
        return Err(format.error("format", "expected format=1"));
    }
    if !super::c_port::valid_name(name.value) {
        return Err(name.error("name", "invalid package name"));
    }
    let language = match language.value {
        "c" => Language::C,
        "c++" => Language::Cpp,
        _ => return Err(language.error("language", "language must be c or c++")),
    };
    let modern_standard = if let Some(standard) = standard {
        match (language, standard.value) {
            (Language::C, "c11") | (Language::Cpp, "c++17") => false,
            (Language::C, "c23") | (Language::Cpp, "c++23") => true,
            _ => return Err(standard.error("standard", "standard must be c11/c23 for C or c++17/c++23 for C++")),
        }
    } else {
        false
    };
    if target.value != "x86_64-orbita" {
        return Err(target.error("target", "expected target=x86_64-orbita"));
    }
    if !version_ok(version.value) {
        return Err(version.error("version", "version must be three numeric components"));
    }
    if license.value.is_empty()
        || license.value.len() > 64
        || !license
            .value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
    {
        return Err(license.error("license", "license must be a single SPDX-style identifier"));
    }
    if permissions.value != "none" {
        return Err(permissions.error("permissions", "v1 requires permissions=none"));
    }
    source_path_syntax(source.value, language).map_err(|error| {
        io::Error::new(error.kind(), format!("line {}, source {:?}: {error}", source.line, source.value))
    })?;
    Ok((name.value, source.value, language, modern_standard, version.value, license.value))
}

/// Restricts every input translation unit to the declared language and a relative path.
fn source_path_syntax(source: &str, language: Language) -> io::Result<()> {
    let extension_ok = match language {
        Language::C => source.ends_with(".c"),
        Language::Cpp => [".cc", ".cpp", ".cxx"].iter().any(|suffix| source.ends_with(suffix)),
    };
    if !extension_ok
        || source.contains(['\\', ':'])
        || source.bytes().any(|b| b.is_ascii_control())
        || source
            .split('/')
            .any(|p| p.is_empty() || matches!(p, "." | ".."))
    {
        return Err(invalid(
            "source must be a relative path with the declared language extension",
        ));
    }
    Ok(())
}

/// Checks the supported plain three-component unsigned version format.
fn version_ok(version: &str) -> bool {
    let fields = version.split('.');
    fields.clone().count() == 3
        && fields.into_iter().all(|s| {
            !s.is_empty()
                && s.bytes().all(|b| b.is_ascii_digit())
                && (s.len() == 1 || !s.starts_with('0'))
                && s.parse::<u32>().is_ok()
        })
}

/// Reads a regular manifest at `path` and resolves its sources next to it.
///
/// Returns a validated package name and absolute regular source paths, in
/// primary-first order. Invalid metadata, a path outside the manifest folder
/// or an I/O failure is reported before invoking a compiler. This is not a sandbox
/// for C source, compiler capabilities or headers.
pub(super) fn read(path: &Path) -> io::Result<PortManifest> {
    if !path.metadata()?.is_file() {
        return Err(invalid("expected a regular manifest file"));
    }
    let mut text = String::new();
    File::open(path)?
        .take((MAX_BYTES + 1) as u64)
        .read_to_string(&mut text)?;
    if text.len() > MAX_BYTES {
        return Err(invalid("manifest exceeds 4096 bytes"));
    }
    let mut required = String::new();
    let mut extra_sources = Vec::new();
    let mut setuid = None;
    let mut setgid = None;
    let mut caps = None;
    let mut caps_inheritable = None;
    let mut caps_effective = false;
    let mut auto_run = None;
    let mut primary_line = 0;
    let mut optional_lines = [0; 6];
    for (index, raw) in text.split_inclusive('\n').enumerate() {
        let line_number = index + 1;
        let assignment = raw.trim().split_once('=').map(|(k, v)| (k, v.trim()));
        let Some((key, value)) = assignment else {
            required.push_str(raw);
            continue;
        };
        let key = if key.trim() == "source-extra" { "source-extra" } else { key };
        let slot = match key {
            "setuid" => Some(0),
            "setgid" => Some(1),
            "caps" => Some(2),
            "caps_inheritable" => Some(3),
            "auto" => Some(4),
            "caps_effective" => Some(5),
            _ => None,
        };
        if let Some(slot) = slot {
            let first = optional_lines[slot];
            if first != 0 {
                return Err(invalid(format!(
                    "line {line_number}: repeated key {key} (first declared at line {first})"
                )));
            }
            optional_lines[slot] = line_number;
        }
        let bad_value = || invalid(format!("line {line_number}: invalid {key}"));
        match key {
            "source-extra" => {
                if extra_sources.len() == MAX_SOURCES - 1 {
                    return Err(invalid(format!("line {line_number}: at most eight source files")));
                }
                extra_sources.push((value, line_number));
            }
            "setuid" => setuid = Some(value.parse::<u32>().map_err(|_| bad_value())?),
            "setgid" => setgid = Some(value.parse::<u32>().map_err(|_| bad_value())?),
            "caps" => caps = Some(u64::from_str_radix(value.trim_start_matches("0x"), 16)
                .map_err(|_| bad_value())?),
            "caps_inheritable" => caps_inheritable = Some(u64::from_str_radix(
                value.trim_start_matches("0x"), 16,
            ).map_err(|_| bad_value())?),
            "auto" => auto_run = Some(match value {
                "0" => false,
                "1" => true,
                _ => return Err(bad_value()),
            }),
            "caps_effective" => caps_effective = match value {
                "0" => false,
                "1" => true,
                _ => return Err(bad_value()),
            },
            _ => {
                if key.trim() == "source" {
                    primary_line = line_number;
                }
                required.push_str(raw);
                continue;
            }
        }
        // Keep the original line number without adding a byte at EOF.
        if raw.ends_with('\n') {
            required.push('\n');
        }
    }
    let (name, declared, language, modern_standard, version, license) = parse(&required)?;
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()?;
    let mut sources = Vec::with_capacity(1 + extra_sources.len());
    for (path, line) in std::iter::once((declared, primary_line)).chain(extra_sources) {
        let annotate = |error: io::Error| {
            io::Error::new(error.kind(), format!("line {line}, source {path:?}: {error}"))
        };
        source_path_syntax(path, language).map_err(annotate)?;
        let source = folder.join(path).canonicalize().map_err(annotate)?;
        if !source.starts_with(&folder) || !source.is_file() {
            return Err(annotate(invalid("source resolves outside its manifest directory or is not regular")));
        }
        if sources.contains(&source) {
            return Err(annotate(invalid("source file is listed more than once")));
        }
        sources.push(source);
    }
    Ok(PortManifest {
        name: name.into(),
        sources,
        language,
        version: version.into(),
        license: license.into(),
        modern_standard,
        setuid,
        setgid,
        caps,
        caps_inheritable,
        caps_effective,
        auto_run,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const GOOD: &str = include_str!("../../../tests/ports/c/hello.orbport");

    #[test]
    fn reads_optional_setid_metadata() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/ports/c/setid.orbport");
        let manifest = read(&path).unwrap();
        assert_eq!(manifest.setuid, Some(1234));
        assert_eq!(manifest.setgid, Some(1234));
        assert_eq!(manifest.caps, None);
        assert!(!manifest.caps_effective);
    }

    #[test]
    fn reads_optional_file_capabilities() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/ports/c/cap-exec.orbport");
        let manifest = read(&path).unwrap();
        assert_eq!(manifest.caps, Some(2));
        assert_eq!(manifest.caps_inheritable, None);
        assert!(manifest.caps_effective);
        assert_eq!(manifest.auto_run, None);
    }

    #[test]
    fn standalone_packaging_never_autoruns_and_fixtures_keep_their_opt_out() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/ports/c");
        let mut manifest = read(&root.join("wait-child.orbport")).unwrap();
        assert_eq!(manifest.auto_run, Some(false));
        assert!(!manifest.autorun_for(true));
        assert!(!manifest.autorun_for(false));
        for opt_in in [Some(true), None] {
            manifest.auto_run = opt_in;
            assert!(manifest.autorun_for(true));
            assert!(!manifest.autorun_for(false));
        }
    }

    #[test]
    fn parses_trusted_fixture_and_windows_line_endings() {
        assert_eq!(parse(GOOD).unwrap(), ("c-hello", "hello.c", Language::C, false, "0.1.0", "MIT"));
        assert_eq!(
            parse(&GOOD.replace('\n', "\r\n")).unwrap(),
            ("c-hello", "hello.c", Language::C, false, "0.1.0", "MIT")
        );
    }

    #[test]
    fn rejects_duplicate_unknown_missing_and_unsupported_fields() {
        for bad in [
            format!("{GOOD}\nname=again"),
            format!("{GOOD}\nscript=run-me"),
            GOOD.replace("format=1", "format=2"),
            GOOD.replace("version=0.1.0", "version=00.1.0"),
            GOOD.replace("language=c", "language=rust"),
            GOOD.replace("language=c", "language=c++"),
            GOOD.replace("target=x86_64-orbita", "target=arm-orbita"),
            GOOD.replace("permissions=none", "permissions=filesystem"),
            GOOD.replace("license=MIT", "license=MIT OR Apache-2.0"),
            GOOD.replace("version=0.1.0", ""),
            " ".repeat(MAX_BYTES + 1),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn cpp_requires_a_matching_extension() {
        let cpp = include_str!("../../../tests/ports/cpp/hello.orbport");
        assert_eq!(parse(cpp).unwrap(), ("cpp-hello", "hello.cpp", Language::Cpp, false, "0.1.0", "MIT"));
        assert!(parse(&cpp.replace("hello.cpp", "hello.c")).is_err());
    }

    #[test]
    fn accepts_only_compatible_standard_names() {
        let cpp = include_str!("../../../tests/ports/cpp/hello.orbport");
        assert!(parse(&format!("{GOOD}\nstandard=c23")).unwrap().3);
        assert!(parse(&format!("{cpp}\nstandard=c++23")).unwrap().3);
        assert!(!parse(&format!("{GOOD}\nstandard=c11")).unwrap().3);
        assert!(!parse(&format!("{cpp}\nstandard=c++17")).unwrap().3);
        for bad in [
            format!("{GOOD}\nstandard=c++23"),
            format!("{cpp}\nstandard=c23"),
            format!("{GOOD}\nstandard="),
            format!("{GOOD}\nstandard=c23 -O0"),
            format!("{GOOD}\nstandard=gnu23"),
            format!("{GOOD}\nstandard=c23\nstandard=c11"),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn source_extras_share_assignment_whitespace_and_preserve_order() {
        let root = std::env::temp_dir().join(format!(
            "orbita-manifest-sources-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        ));
        std::fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let path = root.join("fixture.orbport");
        std::fs::create_dir(root.join("sub")).unwrap();
        for file in ["hello.c", "sub/second part.c", "third.c"] {
            std::fs::write(root.join(file), b"/* manifest test */").unwrap();
        }
        let good = format!("{GOOD}\n  source-extra = sub/second part.c\nsource-extra=third.c\n")
            .replace('\n', "\r\n");
        std::fs::write(&path, &good).unwrap();
        assert_eq!(
            read(&path).unwrap().sources,
            ["hello.c", "sub/second part.c", "third.c"].map(|file| root.join(file).canonicalize().unwrap()),
        );
        let added_line = good.lines().count() + 1;
        for (malformed, kind, label) in [
            ("source-extra = hello.c", io::ErrorKind::InvalidInput, "listed more than once"),
            ("source-extra = missing aux.c", io::ErrorKind::NotFound, "missing aux.c"),
            ("source-extra = third.cpp", io::ErrorKind::InvalidInput, "language extension"),
            ("source-extra =", io::ErrorKind::InvalidInput, "language extension"),
            ("old-option=1", io::ErrorKind::InvalidInput, "unknown key"),
        ] {
            std::fs::write(&path, format!("{good}{malformed}\r\n")).unwrap();
            let error = read(&path).err().expect("reject invalid source manifest");
            assert_eq!(error.kind(), kind, "added {malformed}: {error}");
            let detail = error.to_string();
            assert!(detail.contains(&format!("line {added_line}")) && detail.contains(label), "{detail}");
        }
    }

    #[test]
    fn honors_byte_limit_without_requiring_a_final_line_ending() {
        let root = std::env::temp_dir().join(format!(
            "orbita-manifest-byte-limit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        ));
        std::fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let source = root.join("hello.c");
        std::fs::write(&source, b"/* fixture */").unwrap();
        let path = root.join("size.orbport");
        for eol in ["\n", "\r\n"] {
            for end in ["", eol] {
                let mut manifest = GOOD.lines().collect::<Vec<_>>().join(eol);
                manifest.push_str(eol);
                manifest.push('#');
                manifest.push_str(&"x".repeat(MAX_BYTES - manifest.len() - end.len()));
                manifest.push_str(end);
                assert_eq!(manifest.len(), MAX_BYTES);
                std::fs::write(&path, &manifest).unwrap();
                let result = read(&path).unwrap_or_else(|error| {
                    panic!("size-valid manifest with delimiter {eol:?} and end {end:?}: {error}")
                });
                assert_eq!(result.sources, [source.canonicalize().unwrap()]);
                manifest.push('x');
                std::fs::write(&path, &manifest).unwrap();
                let error = read(&path).expect_err("4097 bytes must still fail");
                assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
                assert_eq!(error.to_string(), "manifest exceeds 4096 bytes");
            }
        }
    }

    #[test]
    fn semantic_errors_name_the_original_field_and_line() {
        let root = std::env::temp_dir().join(format!(
            "orbita-manifest-field-line-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        ));
        std::fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
        }
        let _cleanup = Cleanup(root.clone());
        let path = root.join("fields.orbport");
        for (original, replacement, field) in [
            ("language=c", "language=pascal", "language"),
            ("version=0.1.0", "version=0.beta.0", "version"),
            ("target=x86_64-orbita", "target=aarch64-orbita", "target"),
            ("license=MIT", "license=MIT OR OTHER", "license"),
            ("format=1", "format=2", "format"),
            ("name=c-hello", "name=upper case", "name"),
            ("# standard end", "standard=c++23", "standard"),
        ] {
            for eol in ["\n", "\r\n"] {
                let good = format!("# test\nsource-extra=helper.c\n{GOOD}\n# standard end");
                let changed = good.replace(original, replacement);
                let line = changed.lines().position(|row| row == replacement).unwrap() + 1;
                std::fs::write(&path, changed.lines().collect::<Vec<_>>().join(eol)).unwrap();
                let error = read(&path).expect_err("bad metadata must fail before opening sources");
                assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
                assert!(error.to_string().starts_with(&format!("line {line}, {field}: ")), "{error}");
            }
        }
    }

    #[test]
    fn rejects_nonrelative_sources() {
        for path in [
            "../out.c",
            "/tmp/x.c",
            "a/../../src.c",
            "C:/demo.c",
            "a\\b.c",
            "main.cpp",
        ] {
            assert!(parse(&GOOD.replace("hello.c", path)).is_err(), "{path}");
        }
    }
}
