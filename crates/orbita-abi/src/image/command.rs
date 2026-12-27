//! ORBIMG v5 describes a single x86-64 command with a private linker
//! and libraries. This allocation-free pass checks the complete envelope.
//! The kernel must still verify the mapping plan of each individual member.
use super::{Error, word};
use core::ops::Range;

/// Version 5, architecture 1. Never executable as an SDK package.
pub const MAGIC: [u8; 8] = *b"ORBIMG\x05\x01";
/// Magic, total byte length, u16 executable member count and u16 data file
/// count, little endian. Readers predating resources reject a nonzero high
/// half as more than MAX_FILES. Old images have a zero high half.
pub const HEADER: usize = 16;
/// Maximum total file size. All member ranges must fit inside the image.
pub const MAX_BYTES: usize = 512 << 20;
/// Includes the main program and the application linker.
pub const MAX_FILES: usize = 514;
/// Limit directory growth independently of resource bytes.
pub const MAX_RESOURCES: usize = 4096;
/// Bound the complete data section, including names and record headers.
pub const MAX_RESOURCE_BYTES: usize = 64 << 20;
/// The only supported x86-64 glibc interpreter, supplied as an ORBIMG v3.
pub const LINKER: &str = "ld-linux-x86-64.so.2";
/// Interpreter name passed to the executable at startup.
pub const INTERPRETER: &str = "/lib64/ld-linux-x86-64.so.2";

/// A single basename, never a path. Restrict names before any filesystem
/// lookup, including while resolving dependencies on the build host.
pub fn valid_name(name: &str) -> bool {
    (1..=255).contains(&name.len())
        && !name.starts_with(['.', '-'])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

/// Absolute paths in the process-private data tree. No system libraries,
/// device nodes, dot components or alternate host separators.
pub fn resource_path(name: &str) -> bool {
    let Some(relative) = name
        .strip_prefix("/usr/share/")
        .or_else(|| name.strip_prefix("/etc/fonts/"))
    else {
        return false;
    };
    valid_resource_components(name, relative)
}

/// Data specific to a command can also live next to its executable in
/// /opt/NAME. Neither the executable nor a descendant of it can be data.
/// Other packages' directories are outside this command's private tree.
pub fn resource_path_for(program: &str, name: &str) -> bool {
    if let Some(path) = name.strip_prefix("/opt/") {
        let Some((owner, relative)) = path.split_once('/') else {
            return false;
        };
        return owner == program
            && valid_name(program)
            && relative.split('/').next() != Some(program)
            && valid_resource_components(name, relative);
    }
    resource_path(name)
}

fn valid_resource_components(name: &str, relative: &str) -> bool {
    name.len() <= 512
        && relative.split('/').count() <= 32
        && relative.split('/').all(|part| {
            (1..=255).contains(&part.len())
                && !matches!(part, "." | "..")
                && !part.ends_with([' ', '.'])
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b" ._+-,@".contains(&c))
        })
}

/// Resource records never enter the executable member directory. Reject
/// known program headers instead of accepting an unconverted executable.
pub fn resource_data(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_RESOURCE_BYTES
        && ![&b"\x7fELF"[..], b"ORBIMG", b"ORBEXEC", b"MZ", b"#!"]
            .iter()
            .any(|signature| bytes.starts_with(signature))
}

/// A short console name that fits the delivery filesystem with its
/// `.orbimg` suffix. The browser worker and retired loader are reserved.
pub fn delivery_name(name: &str) -> bool {
    valid_name(name)
        && name.len() + ".orbimg".len() <= 255
        && !name.ends_with('.')
        && !["v8-engine", "elf"]
            .iter()
            .any(|key| name.eq_ignore_ascii_case(key))
}

/// An immutable range relative to the start of the complete command.
#[derive(Clone, Debug)]
pub struct Member<'a> {
    /// Basename for code, absolute private path for resources.
    pub name: &'a str,
    /// File contents, including the mapping plan header for code.
    pub bytes: Range<usize>,
}

/// Validated order, names, inner types and extents. All references are
/// borrowed from a single buffer. No offset is provided by the caller.
#[derive(Clone, Debug)]
pub struct Directory<'a> {
    /// The one command the user requested.
    pub program: Member<'a>,
    /// A v3 program that must not request another interpreter.
    pub linker: Member<'a>,
    modules: Cursor<'a>,
    count: usize,
    data: Cursor<'a>,
    data_count: usize,
}

#[derive(Clone, Debug)]
struct Cursor<'a> {
    tail: &'a [u8],
    position: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (part, rest) = self.tail.split_at_checked(n).ok_or(Error::Length)?;
        self.tail = rest;
        self.position += n;
        Ok(part)
    }

    fn record(&mut self) -> Result<(Member<'a>, &'a [u8]), Error> {
        let header = self.take(8)?;
        let length = word(header, 0) as usize;
        if length > 512 {
            return Err(Error::Length);
        }
        let name = core::str::from_utf8(self.take(length)?).map_err(|_| Error::Format)?;
        let start = self.position;
        let bytes = self.take(word(header, 4) as usize)?;
        Ok((
            Member {
                name,
                bytes: start..self.position,
            },
            bytes,
        ))
    }

    fn file(&mut self, magic: &[u8; 8]) -> Result<Member<'a>, Error> {
        let (member, bytes) = self.record()?;
        if !valid_name(member.name) || bytes.len() < 64 || !bytes.starts_with(magic) {
            return Err(Error::Format);
        }
        Ok(member)
    }
}

const PROGRAM: &[u8; 8] = b"ORBIMG\x03\x01";
const LIBRARY: &[u8; 8] = b"ORBIMG\x04\x01";

impl<'a> Directory<'a> {
    /// Validate every member, including those a particular invocation might
    /// never open. Libraries are strictly ordered, with no aliases or paths.
    pub fn read(data: &'a [u8]) -> Result<Self, Error> {
        if !(HEADER..=MAX_BYTES).contains(&data.len()) || !data.starts_with(&MAGIC) {
            return Err(Error::Format);
        }
        let counts = word(data, 12) as usize;
        let count = counts & 0xffff;
        let data_count = counts >> 16;
        if !(3..=MAX_FILES).contains(&count)
            || data_count > MAX_RESOURCES
            || word(data, 8) as usize != data.len()
        {
            return Err(Error::Length);
        }
        let mut cursor = Cursor {
            tail: &data[HEADER..],
            position: HEADER,
        };
        let program = cursor.file(PROGRAM)?;
        let linker = cursor.file(PROGRAM)?;
        if program.name == LINKER || linker.name != LINKER {
            return Err(Error::Format);
        }
        let modules = cursor.clone();
        let mut previous = "";
        for _ in 2..count {
            let item = cursor.file(LIBRARY)?;
            if item.name <= previous || item.name == LINKER || !item.name.contains(".so") {
                return Err(Error::Format);
            }
            previous = item.name;
        }
        if cursor.tail.len() > MAX_RESOURCE_BYTES {
            return Err(Error::Length);
        }
        let data = cursor.clone();
        let mut previous = "";
        for _ in 0..data_count {
            let (item, bytes) = cursor.record()?;
            // Component order keeps descendants contiguous. A file cannot
            // also be the parent directory of any later entry.
            if !resource_path_for(program.name, item.name)
                || !resource_data(bytes)
                || !item.name.split('/').cmp(previous.split('/')).is_gt()
                || (!previous.is_empty()
                    && item
                        .name
                        .strip_prefix(previous)
                        .is_some_and(|tail| tail.starts_with('/')))
            {
                return Err(Error::Format);
            }
            previous = item.name;
        }
        if !cursor.tail.is_empty() {
            return Err(Error::Length);
        }
        Ok(Self {
            program,
            linker,
            modules,
            count: count - 2,
            data,
            data_count,
        })
    }

    /// The checked library directory in lexical order.
    pub fn libraries(&self) -> impl ExactSizeIterator<Item = Member<'a>> {
        let mut cursor = self.modules.clone();
        (0..self.count).map(move |_| cursor.file(LIBRARY).expect("checked immutable directory"))
    }

    /// Checked data records, separate from the loader and libraries.
    pub fn resources(&self) -> impl ExactSizeIterator<Item = Member<'a>> {
        let mut cursor = self.data.clone();
        (0..self.data_count).map(move |_| cursor.record().expect("checked data directory").0)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::{vec, vec::Vec};

    fn sample(names: &[&str]) -> Vec<u8> {
        let mut v = Vec::from(MAGIC);
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&(names.len() as u32).to_le_bytes());
        for (i, s) in names.iter().enumerate() {
            v.extend_from_slice(&(s.len() as u32).to_le_bytes());
            v.extend_from_slice(&64u32.to_le_bytes());
            v.extend_from_slice(s.as_bytes());
            v.extend_from_slice(if i < 2 { PROGRAM } else { LIBRARY });
            v.extend_from_slice(&[0; 56]);
        }
        let n = v.len() as u32;
        v[8..12].copy_from_slice(&n.to_le_bytes());
        v
    }

    fn with_data(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut v = sample(&["test", LINKER, "libc.so.6"]);
        v[14..16].copy_from_slice(&(entries.len() as u16).to_le_bytes());
        for &(name, data) in entries {
            v.extend_from_slice(&(name.len() as u32).to_le_bytes());
            v.extend_from_slice(&(data.len() as u32).to_le_bytes());
            v.extend_from_slice(name.as_bytes());
            v.extend_from_slice(data);
        }
        let len = v.len() as u32;
        v[8..12].copy_from_slice(&len.to_le_bytes());
        v
    }

    #[test]
    fn data_is_separate_from_libraries_and_all_records_are_checked_before_use() {
        let files = [
            ("/etc/fonts/fonts.conf", &b"config"[..]),
            ("/usr/share/one/icon.png", &b"\x89PNG"[..]),
            ("/usr/share/one-alt/icon.png", &b""[..]),
        ];
        let v = with_data(&files);
        let d = Directory::read(&v).unwrap();
        assert_eq!(d.libraries().len(), 1);
        assert_eq!(d.resources().len(), 3);
        for (r, (name, data)) in d.resources().zip(files) {
            assert_eq!(r.name, name);
            assert_eq!(&v[r.bytes], data);
        }
        for size in d.libraries().last().unwrap().bytes.end..v.len() {
            let mut short = v[..size].to_vec();
            short[8..12].copy_from_slice(&(size as u32).to_le_bytes());
            assert!(Directory::read(&short).is_err());
        }
        for count in [0u16, 1, 4, u16::MAX] {
            let mut mismatch = v.clone();
            mismatch[14..16].copy_from_slice(&count.to_le_bytes());
            assert!(Directory::read(&mismatch).is_err());
        }
    }

    #[test]
    fn app_directory_is_bound_to_the_executable_and_cannot_replace_it() {
        for name in [
            "/opt/test/icudtl.dat",
            "/opt/test/locales/en-US.pak",
            "/opt/test/test-extra/icon.png",
            "/opt/test/images/test",
        ] {
            assert!(
                Directory::read(&with_data(&[(name, b"data")])).is_ok(),
                "{name}"
            );
            assert!(Directory::read(&with_data(&[(name, b"ORBIMG")])).is_err());
        }
        for name in [
            "/opt/test",
            "/opt/test/",
            "/opt/test/test",
            "/opt/test/test/asset",
            "/opt/tests/asset",
            "/opt/test/../other/asset",
            "/opt/test//asset",
            "/opt/test/a/./asset",
            "/opt/test/locales\\icon",
            "/opt/user/test/x",
        ] {
            assert!(
                Directory::read(&with_data(&[(name, b"data")])).is_err(),
                "{name}"
            );
        }
    }

    #[test]
    fn resource_paths_do_not_alias_code_system_files_or_directories() {
        for name in [
            "usr/share/data",
            "/usr/share",
            "/usr/share/",
            "/etc/fonts",
            "/usr/share/../bin/program",
            "/etc/fonts/./data",
            "/usr/share/data//a",
            "/etc/hosts",
            "/dev/input",
            "/proc/self/fd/5",
            "/usr/lib/libc.so.6",
            "/usr/share/sub\\escape",
            "/usr/share/icon\0.png",
            "/usr/share/long.",
        ] {
            assert!(
                Directory::read(&with_data(&[(name, b"data")])).is_err(),
                "{name}"
            );
        }
        let a = "/usr/share/a";
        for other in [a, "/usr/share/a/b", "/etc/fonts/a"] {
            assert!(Directory::read(&with_data(&[(a, b""), (other, b"")])).is_err());
        }
        for data in [&b"\x7fELF"[..], b"ORBIMG", b"ORBEXEC", b"MZ", b"#!/bin/sh"] {
            assert!(Directory::read(&with_data(&[(a, data)])).is_err());
        }
    }

    #[test]
    fn short_names_cannot_escape_delivery_or_claim_a_private_worker() {
        for name in [
            "",
            "/",
            "../app",
            "ELf",
            "v8-EnGine",
            ".sh",
            "x.",
            "a b",
            "a\0b",
        ] {
            assert!(!delivery_name(name));
        }
        for name in ["g++", "xxd-win", "build.1", "a_b"] {
            assert!(delivery_name(name));
        }
        assert!(delivery_name(&"x".repeat(248)));
        assert!(!delivery_name(&"x".repeat(249)));
    }

    #[test]
    fn complete_directory_supports_unaligned_program_and_modules() {
        let v = sample(&["hello", LINKER, "libc.so.6", "libstdc++.so.6"]);
        let d = Directory::read(&v).unwrap();
        assert_eq!(d.program.name, "hello");
        assert_eq!(d.program.bytes, 29..93);
        assert_eq!(d.linker.name, LINKER);
        assert_eq!(
            d.libraries().map(|m| m.name).collect::<Vec<_>>(),
            vec!["libc.so.6", "libstdc++.so.6"]
        );
        for entry in d.libraries() {
            assert!(v[entry.bytes].starts_with(LIBRARY));
        }
    }

    #[test]
    fn rejects_truncated_member_overflows_inner_types_and_unclaimed_tail() {
        let v = sample(&["hello", LINKER, "libc.so.6"]);
        let d = Directory::read(&v).unwrap();
        for n in 0..v.len() {
            let mut short = v[..n].to_vec();
            if n >= HEADER {
                short[8..12].copy_from_slice(&(n as u32).to_le_bytes());
            }
            assert!(Directory::read(&short).is_err());
        }
        for index in [
            6,
            7,
            8,
            12,
            16,
            20,
            d.program.bytes.start,
            d.program.bytes.end,
            d.linker.bytes.start,
            d.libraries().next().unwrap().bytes.start,
        ] {
            let mut bad = v.clone();
            bad[index] ^= 0xff;
            assert!(Directory::read(&bad).is_err());
        }
        let mut tail = v;
        tail.push(0);
        let size = tail.len() as u32;
        tail[8..12].copy_from_slice(&size.to_le_bytes());
        assert!(Directory::read(&tail).is_err());
    }

    #[test]
    fn rejects_ambiguous_names_and_library_shadowing() {
        for name in [
            "", "/", "../app", "a\\b", ".tmp", "-x", "hi\0x", "a:b", "a b", "a\nb",
        ] {
            assert!(!valid_name(name));
            assert!(Directory::read(&sample(&[name, LINKER, "libc.so.6"])).is_err());
        }
        assert!(!valid_name(&"x".repeat(256)));
        for names in [
            &["a", LINKER][..],
            &["a", "ld.so", "a.so"],
            &[LINKER, LINKER, "a.so"],
            &["a", LINKER, LINKER],
            &["a", LINKER, "a.so", "a.so"],
            &["a", LINKER, "b.so", "a.so"],
            &["a", LINKER, "folder/test.so"],
        ] {
            assert!(Directory::read(&sample(names)).is_err());
        }
    }
}
