//! Copy explicit project inputs to the process-local /home. Never mount a
//! host filesystem in the ELF address space or follow overlay links on export.
use crate::store::Store;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

const MAX_IMPORT: u64 = 512 << 20;
const MAX_ENTRIES: usize = 65_536;
const MAX_DEPTH: usize = 64;

fn component(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && !s.contains(['/', '\\', ':'])
        && !s.chars().any(char::is_control)
}

pub(super) fn key(relative: &str) -> Result<String, String> {
    if relative.len() > 4096 - "/home/".len() || !relative.split('/').all(component) {
        return Err(format!("invalid relative project path: {relative}"));
    }
    Ok(format!("/home/{relative}"))
}

pub(super) fn basename(file: &str) -> Result<String, String> {
    key(Path::new(file)
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("invalid project filename")?)
}

fn vacant(tree: &Store, path: &str, directory: bool) -> Result<(), String> {
    for prefix in path
        .match_indices('/')
        .skip(1)
        .map(|(i, _)| &path[..i])
        .chain([path])
    {
        if tree.files.contains_key(prefix) || tree.links.contains_key(prefix) {
            return Err(format!("project name conflict: {prefix}"));
        }
    }
    if !directory && tree.dirs.contains(path) {
        return Err(format!("already a directory: {path}"));
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Import {
    entries: usize,
    bytes: u64,
}

impl Import {
    fn count(&mut self) -> Result<(), String> {
        if self.entries == MAX_ENTRIES {
            return Err("too many project entries".into());
        }
        self.entries += 1;
        Ok(())
    }

    pub(super) fn file(&mut self, tree: &mut Store, path: &Path, dst: &str) -> Result<(), String> {
        self.count()?;
        vacant(tree, dst, false)?;
        let mut f = fs::File::open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .take(MAX_IMPORT - self.bytes + 1);
        let mut data = Vec::new();
        let mut buf = [0; 32 * 1024];
        loop {
            let n = f
                .read(&mut buf)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if n == 0 {
                break;
            }
            self.bytes += n as u64;
            if self.bytes > MAX_IMPORT {
                return Err("project exceeds import budget".into());
            }
            data.try_reserve(n)
                .map_err(|_| "not enough memory to import project")?;
            data.extend_from_slice(&buf[..n]);
        }
        tree.insert(dst, data);
        Ok(())
    }

    /// Keep a stack of pending paths on the heap so deeply nested input
    /// cannot overflow the application's stack.
    pub(super) fn directory(&mut self, tree: &mut Store, root: &str) -> Result<(), String> {
        if root.is_empty() {
            return Err("missing project directory".into());
        }
        let mut stack = vec![(String::new(), 0usize)];
        let root = Path::new(root);
        while let Some((relative, depth)) = stack.pop() {
            if depth >= MAX_DEPTH {
                return Err("project nesting limit exceeded".into());
            }
            for (name, dir) in list(&root.join(&relative))? {
                if !component(&name) {
                    return Err(format!("invalid project entry: {name}"));
                }
                let child = if relative.is_empty() {
                    name
                } else {
                    format!("{relative}/{name}")
                };
                let dst = key(&child)?;
                if dir {
                    self.count()?;
                    vacant(tree, &dst, true)?;
                    tree.mkdir_all(&dst);
                    stack.push((child, depth + 1));
                } else {
                    self.file(tree, &root.join(child), &dst)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "orbita")]
fn list(path: &Path) -> Result<Vec<(String, bool)>, String> {
    let path = path.to_str().ok_or("invalid directory name")?;
    let entries = orbita_sdk::sys::fs::list_dir(path).map_err(|e| format!("{path}: {e:?}"))?;
    Ok(entries
        .into_iter()
        .map(|mut name| {
            let directory = name.ends_with('/');
            if directory {
                name.pop();
            }
            (name, directory)
        })
        .collect())
}

#[cfg(not(target_os = "orbita"))]
fn list(path: &Path) -> Result<Vec<(String, bool)>, String> {
    let fail = |e| format!("{}: {e}", path.display());
    fs::read_dir(path)
        .map_err(fail)?
        .map(|e| {
            let e = e.map_err(fail)?;
            let kind = e.file_type().map_err(fail)?;
            if !kind.is_dir() && !kind.is_file() {
                return Err(format!(
                    "not a regular project entry: {}",
                    e.path().display()
                ));
            }
            Ok((
                e.file_name().into_string().map_err(|_| "non-UTF-8 input")?,
                kind.is_dir(),
            ))
        })
        .collect()
}

/// Exports always refer to real files below /home. A symlink in the private
/// tree cannot redirect an explicit output to another ELF file.
pub(super) fn export(tree: &Store, src: &str, output: &str) -> Result<(), String> {
    if !src.starts_with("/home/") || tree.resolve(src).ok().as_deref() != Some(src) {
        return Err(format!("invalid output path: {src}"));
    }
    let bytes = tree
        .files
        .get(src)
        .ok_or_else(|| format!("missing output {src}"))?;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|e| format!("{output}: {e}"))?;
    if let Err(e) = f.write_all(bytes).and_then(|_| f.flush()) {
        drop(f);
        let _ = fs::remove_file(output);
        return Err(format!("{output}: {e}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_names_are_relative_and_cannot_cross_links() {
        for s in [
            "",
            "/",
            "../other",
            "x/../y",
            "./src",
            "src//lib.rs",
            "dir/",
            "/home/user",
            "x\ny",
            "C:\\",
            "a\\b",
            "a:b",
        ] {
            assert!(key(s).is_err(), "{s}");
        }
        assert_eq!(key("проект/src/lib.rs").unwrap(), "/home/проект/src/lib.rs");
        let mut tree = Store::new();
        tree.links.insert("/home/link".into(), "/usr/bin".into());
        assert!(vacant(&tree, "/home/link/test", false).is_err());
        assert!(export(&tree, "/home/link/test", "unused").is_err());
        tree.insert("/home/source", vec![]);
        assert!(vacant(&tree, "/home/source", true).is_err());
        assert!(vacant(&tree, "/home/source/file", false).is_err());
        assert!(vacant(&tree, "/home", false).is_err());
    }

    #[test]
    fn import_keeps_relative_layout_and_export_never_clobbers_files() {
        let tmp = std::env::temp_dir().join(format!("orbita-project-{}", std::process::id()));
        fs::create_dir(&tmp).unwrap();
        let src = tmp.join("src");
        fs::create_dir(&src).unwrap();
        let input = src.join("main.rs");
        fs::write(&input, b"fn main() {}").unwrap();
        let mut tree = Store::new();
        let mut import = Import::default();
        import.directory(&mut tree, tmp.to_str().unwrap()).unwrap();
        assert_eq!(import.entries, 2);
        assert_eq!(import.bytes, 12);
        assert_eq!(&*tree.file("/home/src/main.rs").unwrap(), b"fn main() {}");
        tree.insert("/home/output", b"rebuilt".to_vec());
        assert!(export(&tree, "/home/output", input.to_str().unwrap()).is_err());
        assert_eq!(fs::read(&input).unwrap(), b"fn main() {}");
        let out = tmp.join("result");
        export(&tree, "/home/output", out.to_str().unwrap()).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"rebuilt");
        import.bytes = MAX_IMPORT;
        assert!(import.file(&mut tree, &out, "/home/too-large").is_err());
        assert!(!tree.files.contains_key("/home/too-large"));
        fs::remove_file(out).unwrap();
        fs::remove_file(input).unwrap();
        fs::remove_dir(src).unwrap();
        fs::remove_dir(tmp).unwrap();
    }
}
