//! Build a private ORBIMG command from a glibc executable. Never invoke ldd,
//! execute an input, search the host PATH or follow an embedded runpath.
//! All module data comes from the explicit sysroot.
use crate::{native::bounded, ready, workspace_root};
use object::{
    LittleEndian as Le, elf,
    read::elf::{Dyn, FileHeader, ProgramHeader},
};
use orbita_linux_abi::image::command::{self, LINKER, MAX_BYTES, MAX_FILES, valid_name};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::{self, Error, Write};
use std::path::{Path, PathBuf};

mod resources;

fn malformed(e: object::read::Error) -> Error {
    Error::other(e.to_string())
}

/// Read only PT_DYNAMIC and the file-backed PT_LOAD containing its
/// strings. Section headers are neither required nor authoritative.
fn needed(source: &[u8], primary: bool) -> io::Result<Vec<String>> {
    let h = elf::FileHeader64::<Le>::parse(source).map_err(malformed)?;
    let kind = h.e_type(Le);
    if !h.is_little_endian()
        || h.e_machine(Le) != elf::EM_X86_64
        || !(kind == elf::ET_DYN || (primary && kind == elf::ET_EXEC))
    {
        return Err(Error::other(
            "expected an x86-64 program or relocatable library",
        ));
    }
    let headers = h.program_headers(Le, source).map_err(malformed)?;
    if headers.len() > 512 {
        return Err(Error::other("too many program headers"));
    }
    let mut segments = headers.iter().filter(|s| s.p_type(Le) == elf::PT_DYNAMIC);
    let Some(segment) = segments.next() else {
        return Err(Error::other("no dynamic metadata"));
    };
    if segments.next().is_some() || segment.p_filesz(Le) > 65536 || segment.p_filesz(Le) % 16 != 0 {
        return Err(Error::other("invalid dynamic segment"));
    }
    let entries = segment
        .dynamic(Le, source)
        .map_err(malformed)?
        .ok_or_else(|| Error::other("empty dynamic segment"))?;
    let (mut addr, mut len, mut terminated) = (None, None, false);
    let mut offsets = Vec::new();
    for d in entries {
        let v = d.d_val(Le);
        match d.d_tag(Le) {
            elf::DT_NULL => {
                terminated = true;
                break;
            }
            elf::DT_STRTAB if addr.is_none() => addr = Some(v),
            elf::DT_STRSZ if len.is_none() => len = Some(v),
            elf::DT_STRTAB | elf::DT_STRSZ => {
                return Err(Error::other("duplicate dynamic string table"));
            }
            elf::DT_NEEDED => offsets.push(v),
            elf::DT_CONFIG
            | elf::DT_AUDIT
            | elf::DT_DEPAUDIT
            | elf::DT_FILTER
            | elf::DT_AUXILIARY => {
                return Err(Error::other("unsupported secondary loader request"));
            }
            _ => {}
        }
    }
    let (Some(addr), Some(len)) = (addr, len) else {
        return Err(Error::other("missing dynamic string table"));
    };
    if !terminated
        || offsets.len() > MAX_FILES
        || len == 0
        || len > source.len() as u64
        || addr.checked_add(len).is_none()
    {
        return Err(Error::other("incomplete or oversized dynamic metadata"));
    }
    let mut strings = None;
    for s in headers.iter().filter(|s| s.p_type(Le) == elf::PT_LOAD) {
        if let Some(data) = s
            .data_range(Le, source, addr, len)
            .map_err(|_| Error::other("invalid load segment"))?
            && strings.replace(data).is_some()
        {
            return Err(Error::other("ambiguous dependency table"));
        }
    }
    let strings = strings.ok_or_else(|| Error::other("unmapped dependency table"))?;
    offsets
        .into_iter()
        .map(|pos| {
            let name = usize::try_from(pos)
                .ok()
                .and_then(|i| strings.get(i..))
                .and_then(|s| s.iter().take(256).position(|b| *b == 0).map(|n| &s[..n]))
                .and_then(|s| std::str::from_utf8(s).ok())
                .filter(|s| valid_name(s) && s.contains(".so"))
                .ok_or_else(|| Error::other("invalid dependency basename"))?;
            Ok(name.to_owned())
        })
        .collect()
}

fn find(root: &Path, name: &str) -> io::Result<PathBuf> {
    if !valid_name(name) {
        return Err(Error::other("expected a single module name"));
    }
    for base in [
        "usr/lib/x86_64-linux-gnu",
        "lib/x86_64-linux-gnu",
        "usr/lib64",
        "lib64",
        "usr/lib",
        "lib",
    ] {
        let file = match root.join(base).join(name).canonicalize() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            value => value?,
        };
        if !file.starts_with(root) || !file.is_file() {
            return Err(Error::other(format!(
                "{name}: not a file beneath the sysroot"
            )));
        }
        return Ok(file);
    }
    Err(Error::other(format!(
        "{name}: dependency not found beneath {}",
        root.display()
    )))
}

fn collect(root: &Path, program: &[u8], mut budget: usize) -> io::Result<Vec<(String, Vec<u8>)>> {
    let mut modules = BTreeMap::new();
    let mut pending = BTreeSet::new();
    pending.extend(needed(program, true)?);
    while let Some(name) = pending.pop_first() {
        if name == LINKER || modules.contains_key(&name) {
            continue;
        }
        if modules.len() + pending.len() >= MAX_FILES - 2 {
            return Err(Error::other("too many dependencies"));
        }
        let source = bounded(&find(root, &name)?, budget as u64)?;
        budget -= source.len();
        let children = needed(&source, false).map_err(|e| Error::other(format!("{name}: {e}")))?;
        modules.insert(name, source);
        pending.extend(
            children
                .into_iter()
                .filter(|n| n != LINKER && !modules.contains_key(n)),
        );
    }
    Ok(modules.into_iter().collect())
}

pub(super) fn prepare(root: &Path, file: &Path, output: &Path, data: &[String]) -> io::Result<()> {
    let root = root.canonicalize()?;
    if !root.is_dir() || !file.is_file() {
        return Err(Error::other(
            "expected a sysroot directory and a regular program file",
        ));
    }
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| valid_name(n))
        .ok_or_else(|| Error::other("unsupported command name"))?;
    let linker = ready::read_editor(&workspace_root())?;
    let program = bounded(file, (MAX_BYTES - linker.len()) as u64)?;
    let modules = collect(&root, &program, MAX_BYTES - linker.len() - program.len())?;
    let count = modules.len();
    let files = resources::collect(&root, name, data)?;
    let resources = files.len();
    let image = command::import_with_resources(name, program, linker, modules, files)
        .map_err(Error::other)?;
    let mut new = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output)?;
    new.write_all(&image)?;
    new.sync_all()?;
    println!(
        "{} -> {} (ORBIMG v5, {count} libraries, {resources} resources, {} bytes)",
        file.display(),
        output.display(),
        image.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Minimal PT_LOAD + PT_DYNAMIC, no sections. There is deliberately no
    // entry point: dependency discovery must never try to run this file.
    fn metadata(names: &[&str]) -> Vec<u8> {
        let mut bytes = vec![0; 1024];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16] = 3;
        bytes[18] = 62;
        bytes[20] = 1;
        bytes[32] = 64;
        bytes[52] = 64;
        bytes[54] = 56;
        bytes[56] = 2;
        let mut offset = 513;
        let mut fields = vec![(5u64, 0x1200u64), (10, 512)];
        for name in names {
            fields.push((1, (offset - 512) as u64));
            bytes[offset..offset + name.len()].copy_from_slice(name.as_bytes());
            offset += name.len() + 1;
        }
        fields.push((0, 0));
        for (i, (kind, start, length)) in [(1, 0u64, 1024u64), (2, 256, fields.len() as u64 * 16)]
            .into_iter()
            .enumerate()
        {
            let at = 64 + 56 * i;
            bytes[at] = kind;
            bytes[at + 4] = 4;
            bytes[at + 8..at + 16].copy_from_slice(&start.to_le_bytes());
            bytes[at + 16..at + 24].copy_from_slice(&(0x1000 + start).to_le_bytes());
            bytes[at + 32..at + 40].copy_from_slice(&length.to_le_bytes());
            bytes[at + 40..at + 48].copy_from_slice(&length.to_le_bytes());
        }
        for (i, (kind, value)) in fields.into_iter().enumerate() {
            let at = 256 + i * 16;
            bytes[at..at + 8].copy_from_slice(&kind.to_le_bytes());
            bytes[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn segments_resolve_needed_names_without_sections_or_execution() {
        let example = metadata(&["libc.so.6", "libstdc++.so.6"]);
        assert_eq!(
            needed(&example, true).unwrap(),
            ["libc.so.6", "libstdc++.so.6"]
        );
        let mut absolute = example.clone();
        absolute[16..18].copy_from_slice(&elf::ET_EXEC.0.to_le_bytes());
        assert!(needed(&absolute, false).is_err());
        assert_eq!(
            needed(&absolute, true).unwrap(),
            needed(&example, false).unwrap()
        );
        for name in [
            "",
            "/tmp/file.so",
            "relative/other.so",
            "..",
            "lib",
            "bad name.so",
        ] {
            assert!(needed(&metadata(&[name]), true).is_err());
        }
        for (at, value) in [(18, 1), (64, 4), (120, 1), (256, 10), (272, 5), (320, 1)] {
            let mut bad = example.clone();
            bad[at] = value;
            assert!(needed(&bad, true).is_err(), "offset {at}");
        }
        for pos in [264, 280, 296] {
            let mut bad = example.clone();
            bad[pos..pos + 8].fill(0xff);
            assert!(needed(&bad, true).is_err());
        }
        assert!(needed(&example[..1023], true).is_err());
    }

    #[test]
    fn closure_deduplicates_cycles_and_limits_reads_to_root_and_total_budget() {
        let base = std::env::temp_dir().join(format!("orbita-closure-{}", std::process::id()));
        std::fs::create_dir(&base).unwrap();
        let root = base.canonicalize().unwrap().join("tree");
        let lib = root.join("usr/lib");
        std::fs::create_dir_all(&lib).unwrap();
        let command = metadata(&["b.so", "a.so", "a.so"]);
        std::fs::write(lib.join("a.so"), metadata(&["b.so", LINKER])).unwrap();
        assert!(collect(&root, &command, 2048).is_err());
        std::fs::write(lib.join("b.so"), metadata(&["a.so"])).unwrap();
        assert!(collect(&root, &command, 2047).is_err());
        assert_eq!(
            collect(&root, &command, 2048)
                .unwrap()
                .iter()
                .map(|(k, _)| k.as_str())
                .collect::<Vec<_>>(),
            ["a.so", "b.so"]
        );
        assert!(find(&root, "../a.so").is_err());
        #[cfg(unix)]
        {
            std::fs::write(base.join("external"), metadata(&[])).unwrap();
            std::os::unix::fs::symlink(base.join("external"), lib.join("c.so")).unwrap();
            assert!(collect(&root, &metadata(&["c.so"]), 1024).is_err());
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
