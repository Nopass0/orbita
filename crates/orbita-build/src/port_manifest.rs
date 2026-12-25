//! Bounded declarative v1 source manifests. No commands or inherited permissions.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const MAX_BYTES: usize = 4096;
const KEYS: [&str; 8] = [
    "format",
    "name",
    "language",
    "source",
    "version",
    "target",
    "license",
    "permissions",
];

const OPTIONAL_KEYS: [&str; 6] = [
    "setuid",
    "setgid",
    "caps",
    "caps_inheritable",
    "caps_effective",
    "auto",
];

/// Check the original manifest before separating its optional metadata.
fn validate_unique_keys(text: &str) -> io::Result<()> {
    if text.len() > MAX_BYTES {
        return Err(invalid("manifest exceeds 4096 bytes"));
    }
    let mut seen = [None; KEYS.len() + OPTIONAL_KEYS.len()];
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, _)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let Some(position) = KEYS.iter().chain(&OPTIONAL_KEYS).position(|&k| k == key) else {
            continue;
        };
        let number = i + 1;
        if let Some(first) = seen[position].replace(number) {
            return Err(invalid(format!(
                "line {number}: repeated key {key} (first declared on line {first})"
            )));
        }
    }
    Ok(())
}

/// Freestanding compiler selected by a validated source manifest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Language {
    C,
    Cpp,
}

/// A manifest accepted by a single-file freestanding backend.
#[derive(Debug)]
pub(super) struct PortManifest {
    pub name: String,
    pub source: PathBuf,
    pub language: Language,
    pub setuid: Option<u32>,
    pub setgid: Option<u32>,
    pub caps: Option<u64>,
    pub caps_inheritable: Option<u64>,
    pub caps_effective: bool,
    pub auto_run: Option<bool>,
}

/// An invalid manifest is a user input error, not a failed compiler job.
fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

/// Parses a bounded UTF-8 manifest without opening its source. All v1
/// fields are mandatory; unknown and duplicate keys are rejected.
fn parse(text: &str) -> io::Result<(&str, &str, Language)> {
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
        if values[j].replace(value.trim()).is_some() {
            return Err(invalid(format!("line {}: repeated key {key}", i + 1)));
        }
    }
    if let Some(i) = values.iter().position(Option::is_none) {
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
    ] = values.map(Option::unwrap);
    if format != "1" {
        return Err(invalid("expected format=1"));
    }
    if !super::c_port::valid_name(name) {
        return Err(invalid("invalid package name"));
    }
    let language = match language {
        "c" => Language::C,
        "c++" => Language::Cpp,
        _ => return Err(invalid("language must be c or c++")),
    };
    if target != "x86_64-orbita" {
        return Err(invalid("expected target=x86_64-orbita"));
    }
    if !version_ok(version) {
        return Err(invalid("version must be three numeric components"));
    }
    if license.is_empty()
        || license.len() > 64
        || !license
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
    {
        return Err(invalid("license must be a single SPDX-style identifier"));
    }
    if permissions != "none" {
        return Err(invalid("v1 requires permissions=none"));
    }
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
    Ok((name, source, language))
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

/// Reads a regular manifest at `path` and resolves its source next to it.
///
/// The result contains a validated package name and an absolute regular
/// source path. Invalid metadata, a symlink escape or an I/O failure
/// returns an error before invoking the C compiler. This is not a sandbox
/// for C source, compiler capabilities or headers.
pub(super) fn read(path: &Path) -> io::Result<PortManifest> {
    if !path.metadata()?.is_file() {
        return Err(invalid("expected a regular manifest file"));
    }
    let mut text = String::new();
    File::open(path)?
        .take((MAX_BYTES + 1) as u64)
        .read_to_string(&mut text)?;
    validate_unique_keys(&text)?;
    let mut required = String::new();
    let mut setuid = None;
    let mut setgid = None;
    let mut caps = None;
    let mut caps_inheritable = None;
    let mut caps_effective = false;
    let mut auto_run = None;
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(value) = line.strip_prefix("setuid=") {
            setuid = Some(value.trim().parse::<u32>().map_err(|_| invalid("invalid setuid"))?);
        } else if let Some(value) = line.strip_prefix("setgid=") {
            setgid = Some(value.trim().parse::<u32>().map_err(|_| invalid("invalid setgid"))?);
        } else if let Some(value) = line.strip_prefix("caps=") {
            caps = Some(u64::from_str_radix(value.trim().trim_start_matches("0x"), 16)
                .map_err(|_| invalid("invalid caps"))?);
        } else if let Some(value) = line.strip_prefix("caps_inheritable=") {
            caps_inheritable = Some(u64::from_str_radix(
                value.trim().trim_start_matches("0x"), 16,
            ).map_err(|_| invalid("invalid caps_inheritable"))?);
        } else if let Some(value) = line.strip_prefix("auto=") {
            auto_run = match value.trim() {
                "0" => Some(false),
                "1" => Some(true),
                _ => return Err(invalid("auto must be 0 or 1")),
            };
        } else if let Some(value) = line.strip_prefix("caps_effective=") {
            caps_effective = match value.trim() {
                "0" => false,
                "1" => true,
                _ => return Err(invalid("caps_effective must be 0 or 1")),
            };
        } else {
            required.push_str(raw);
            required.push('\n');
        }
    }
    let (name, declared, language) = parse(&required)?;
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()?;
    let source = folder.join(declared).canonicalize()?;
    if !source.starts_with(&folder) || !source.is_file() {
        return Err(invalid(
            "source resolves outside its manifest directory or is not regular",
        ));
    }
    Ok(PortManifest {
        name: name.into(),
        source,
        language,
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
    fn original_line_numbers_include_comments_and_optional_fields() {
        for newline in ["\n", "\r\n"] {
            let text = ["# comment", "auto=0", "", "name=demo", "auto=0"].join(newline);
            let error = validate_unique_keys(&text).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert_eq!(
                error.to_string(),
                "line 5: repeated key auto (first declared on line 2)"
            );
            let text = ["name=demo", "auto=0", "# comment", "name=demo"].join(newline);
            assert_eq!(
                validate_unique_keys(&text).unwrap_err().to_string(),
                "line 4: repeated key name (first declared on line 1)"
            );
            let text = ["# auto=0", "auto=0", "name=demo"].join(newline);
            validate_unique_keys(&text).unwrap();
        }
    }

    #[test]
    fn validates_limit_on_complete_manifest() {
        assert!(validate_unique_keys(&" ".repeat(MAX_BYTES)).is_ok());
        assert!(validate_unique_keys(&" ".repeat(MAX_BYTES + 1)).is_err());
    }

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
    fn parses_trusted_fixture_and_windows_line_endings() {
        assert_eq!(parse(GOOD).unwrap(), ("c-hello", "hello.c", Language::C));
        assert_eq!(
            parse(&GOOD.replace('\n', "\r\n")).unwrap(),
            ("c-hello", "hello.c", Language::C)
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
        assert_eq!(parse(cpp).unwrap(), ("cpp-hello", "hello.cpp", Language::Cpp));
        assert!(parse(&cpp.replace("hello.cpp", "hello.c")).is_err());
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
