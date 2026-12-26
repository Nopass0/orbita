//! Parse the main section of a JAR manifest. No dependency or class-path
//! resolution is performed. Every selected class must come from this ZIP.
use super::{Cancellation, Error, MAX_CLASS, Result};
use Error::Archive as Bad;
#[cfg(test)]
use alloc::format;
use alloc::{string::String, vec::Vec};

const MAX_CLASSES: usize = 16;

pub(super) struct Archive {
    pub main: String,
    pub classes: Vec<(String, Vec<u8>)>,
}

pub(super) fn class_name(s: &str, separator: char) -> bool {
    !s.is_empty()
        && s.len() <= 192
        && s.split(separator).all(|part| {
            let mut it = part.bytes();
            it.next()
                .is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'_' | b'$'))
                && it.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
        })
}

fn manifest(bytes: &[u8]) -> Result<String> {
    let text = core::str::from_utf8(bytes).map_err(|_| Bad)?;
    let mut field = String::new();
    let mut found = None;
    let mut version = false;
    for line in text.lines().chain(core::iter::once("")) {
        if line.len() > 512 || line.chars().any(char::is_control) {
            return Err(Bad);
        }
        if let Some(rest) = line.strip_prefix(' ') {
            if field.is_empty() || field.len() + rest.len() > 1024 {
                return Err(Bad);
            }
            field.push_str(rest);
            continue;
        }
        if !field.is_empty() {
            let (key, value) = field.split_once(": ").ok_or(Bad)?;
            if key.eq_ignore_ascii_case("Manifest-Version") {
                if version || value != "1.0" {
                    return Err(Bad);
                }
                version = true;
            } else if key.eq_ignore_ascii_case("Main-Class") {
                if found.is_some() || !class_name(value, '.') {
                    return Err(Bad);
                }
                found = Some(value.replace('.', "/"));
            } else if key.eq_ignore_ascii_case("Class-Path")
                || (key.eq_ignore_ascii_case("Multi-Release")
                    && !value.eq_ignore_ascii_case("false"))
            {
                return Err(Error::Unsupported);
            }
        }
        if line.is_empty() {
            break;
        }
        field.clear();
        field.push_str(line);
    }
    if !version {
        return Err(Bad);
    }
    found.ok_or(Error::Main)
}

pub(super) fn load(bytes: &[u8], signal: &Cancellation) -> Result<Archive> {
    let zip = orbita_zip::Archive::open(bytes).map_err(|_| Bad)?;
    let mut entries = Vec::new();
    for (index, name) in zip.names().enumerate() {
        if index >= 128 {
            return Err(Error::Limit);
        }
        if let Some(class) = name.strip_suffix(".class") {
            if !class_name(class, '/') {
                return Err(Bad);
            }
            if entries.len() >= MAX_CLASSES {
                return Err(Error::Limit);
            }
            entries.push((class, name));
        }
        if name.starts_with("META-INF/versions/")
            || [".jar", ".so", ".dll", ".dylib"]
                .iter()
                .any(|ext| name.ends_with(ext))
        {
            return Err(Error::Unsupported);
        }
    }
    let data = zip
        .extract("META-INF/MANIFEST.MF", 16 * 1024)
        .map_err(|_| Bad)?
        .ok_or(Bad)?;
    let main = manifest(&data)?;
    if !entries.iter().any(|(key, _)| *key == main) {
        return Err(Error::Main);
    }
    let mut classes = Vec::with_capacity(entries.len());
    let mut remaining = MAX_CLASS;
    for (class, name) in entries {
        signal.check()?;
        let data = zip
            .extract(name, remaining)
            .map_err(|e| match e {
                orbita_zip::Error::Limit => Error::Limit,
                _ => Bad,
            })?
            .ok_or(Bad)?;
        remaining = remaining.checked_sub(data.len()).ok_or(Error::Limit)?;
        classes.push((String::from(class), data))
    }
    Ok(Archive { main, classes })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn main_class_respects_continuations_and_main_section() {
        let expected = Ok(String::from("demo/Orbit"));
        assert_eq!(
            manifest(b"Manifest-Version: 1.0\r\nMain-Class: demo.Or\r\n bit\r\n\r\n"),
            expected
        );
        for extra in [
            "Main-Class: ../Bad",
            "Main-Class: demo/Orbit",
            "Main-Class: a.x\nMain-Class: b.y",
            "Main-Class: a.x\nClass-Path: file.jar",
            "Main-Class: a.x\nMulti-Release: true",
            "\nName: a\nMain-Class: a.x",
        ] {
            assert!(manifest(format!("Manifest-Version: 1.0\n{extra}\n").as_bytes()).is_err());
        }
    }
}
