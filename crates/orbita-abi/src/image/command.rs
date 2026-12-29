//! ORBIMG v5 describes a single x86-64 command with a private linker
//! and libraries, optionally with private helper programs. This
//! allocation-free pass checks the complete envelope.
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
/// Includes the main program, application linker, libraries and helpers.
pub const MAX_FILES: usize = 514;
/// Bound the additional executable names checked against every resource.
pub const MAX_HELPERS: usize = 16;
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
    resource_path_excluding(program, name, &[])
}

fn resource_path_excluding(program: &str, name: &str, helpers: &[&str]) -> bool {
    if let Some(path) = name.strip_prefix("/opt/") {
        let Some((owner, relative)) = path.split_once('/') else {
            return false;
        };
        let first = relative.split('/').next().unwrap_or_default();
        return owner == program
            && valid_name(program)
            && first != program
            && !helpers.contains(&first)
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

/// A helper can occupy exactly one sibling of the primary executable.
/// The application directory is derived from the primary, never the helper.
pub fn helper_name(program: &str, name: &str) -> bool {
    valid_name(program)
        && delivery_name(name)
        && !name.eq_ignore_ascii_case(program)
        && !name.eq_ignore_ascii_case("telegram")
        && !name.contains(".so")
}

/// A library loaded by its exact private pathname, never by SONAME
/// search. Reserve the executable and reject traversal before host I/O.
pub fn private_library_path(program: &str, name: &str) -> bool {
    let Some((owner, tail)) = name.strip_prefix("/opt/").and_then(|s| s.split_once('/')) else {
        return false;
    };
    let leaf = tail.rsplit('/').next().unwrap_or_default();
    owner == program
        && resource_path_for(program, name)
        && tail
            .split('/')
            .all(|part| valid_name(part) && !part.contains(".."))
        && leaf != LINKER
        && (leaf.ends_with(".so") || leaf.contains(".so."))
}

fn below(path: &str, parent: &str) -> bool {
    !parent.is_empty()
        && path
            .strip_prefix(parent)
            .is_some_and(|s| s.starts_with('/'))
}

// Component order keeps descendants contiguous. A file cannot also be
// the parent of a subsequent entry. Flat library names keep their order.
fn follows(path: &str, previous: &str) -> bool {
    path.split('/').cmp(previous.split('/')).is_gt() && !below(path, previous)
}

/// An immutable range relative to the start of the complete command.
#[derive(Clone, Debug)]
pub struct Member<'a> {
    /// Basename for programs and plain libraries, absolute path for private files.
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
    library_count: usize,
    helpers: Cursor<'a>,
    helper_count: usize,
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

    fn library(&mut self, program: &str) -> Result<Member<'a>, Error> {
        let (member, bytes) = self.record()?;
        let name = member.name;
        if bytes.len() < 64
            || !bytes.starts_with(LIBRARY)
            || !(valid_name(name) && name != LINKER && name.contains(".so")
                || private_library_path(program, name))
        {
            return Err(Error::Format);
        }
        Ok(member)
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
    /// never open. Libraries are strictly ordered, with no aliases.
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
        let mut library_count = 0;
        let mut private_count = 0;
        let mut previous = "";
        for _ in 2..count {
            // Older readers reject a v3 in this section. Require all v4
            // modules first so the two groups have one canonical order.
            let mut next = cursor.clone();
            let Ok(item) = next.library(program.name) else {
                break;
            };
            let local = item.name.starts_with('/');
            // Ordinary v5 images compare bare SONAMEs directly, as before.
            let ordered = if local || previous.starts_with('/') {
                follows(item.name, previous)
            } else {
                item.name > previous
            };
            if !ordered {
                return Err(Error::Format);
            }
            cursor = next;
            library_count += 1;
            private_count += usize::from(local);
            previous = item.name;
        }
        let helper_count = count - 2 - library_count;
        if library_count == 0 || helper_count > MAX_HELPERS {
            return Err(Error::Length);
        }
        let helpers = cursor.clone();
        let mut names = [""; MAX_HELPERS];
        let mut previous = "";
        for name in &mut names[..helper_count] {
            let item = cursor.file(PROGRAM)?;
            if item.name <= previous || !helper_name(program.name, item.name) {
                return Err(Error::Format);
            }
            *name = item.name;
            previous = item.name;
        }
        // Absolute library names sort before every basename. Merge only
        // this prefix with the resource list in linear time, without
        // allocating a pathname table or walking module contents again.
        let mut code = modules.clone();
        let mut private = (0..private_count)
            .map(move |_| code.record().expect("checked immutable library").0.name)
            .peekable();
        for path in private.clone() {
            if !resource_path_excluding(program.name, path, &names[..helper_count]) {
                return Err(Error::Format);
            }
        }
        if cursor.tail.len() > MAX_RESOURCE_BYTES {
            return Err(Error::Length);
        }
        let data = cursor.clone();
        let mut previous = "";
        for _ in 0..data_count {
            let (item, bytes) = cursor.record()?;
            while let Some(&path) = private.peek() {
                if path == item.name || below(path, item.name) || below(item.name, path) {
                    return Err(Error::Format);
                }
                if path.split('/').cmp(item.name.split('/')).is_gt() {
                    break;
                }
                private.next();
            }
            if !resource_path_excluding(program.name, item.name, &names[..helper_count])
                || !resource_data(bytes)
                || !follows(item.name, previous)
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
            library_count,
            helpers,
            helper_count,
            data,
            data_count,
        })
    }

    /// The checked library directory in component order.
    pub fn libraries(&self) -> impl ExactSizeIterator<Item = Member<'a>> {
        let mut cursor = self.modules.clone();
        (0..self.library_count)
            .map(move |_| cursor.record().expect("checked immutable directory").0)
    }

    /// Explicitly listed v3 programs, each named by a single basename.
    pub fn helpers(&self) -> impl ExactSizeIterator<Item = Member<'a>> {
        let mut cursor = self.helpers.clone();
        (0..self.helper_count).map(move |_| cursor.file(PROGRAM).expect("checked helper directory"))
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
        with_helpers(&[], entries)
    }

    fn with_helpers(helpers: &[&str], entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut v = sample(&["test", LINKER, "libc.so.6"]);
        v[12..14].copy_from_slice(&(3 + helpers.len() as u16).to_le_bytes());
        for &name in helpers {
            v.extend_from_slice(&(name.len() as u32).to_le_bytes());
            v.extend_from_slice(&64u32.to_le_bytes());
            v.extend_from_slice(name.as_bytes());
            v.extend_from_slice(PROGRAM);
            v.extend_from_slice(&[0; 56]);
        }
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
    fn helpers_have_a_separate_ordered_group_and_reserve_their_own_paths() {
        let v = with_helpers(
            &["a", "helper"],
            &[
                ("/opt/test/helper-icons/a", b"icon"),
                ("/usr/share/helper", b"x"),
            ],
        );
        let dir = Directory::read(&v).unwrap();
        assert_eq!(dir.libraries().len(), 1);
        assert_eq!(
            dir.helpers().map(|m| m.name).collect::<Vec<_>>(),
            ["a", "helper"]
        );
        assert_eq!(dir.resources().len(), 2);
        for name in ["/opt/test/helper", "/opt/test/helper/icon", "/opt/test/a/b"] {
            assert!(Directory::read(&with_helpers(&["a", "helper"], &[(name, b"")])).is_err());
        }
        for name in [
            "test",
            "TEST",
            LINKER,
            "libc.so.6",
            ".",
            "../helper",
            "x/y",
            "/opt/test/a",
            "elf",
            "telegram",
            "v8-engine",
            "foo.",
            "-foo",
        ] {
            assert!(
                Directory::read(&with_helpers(&[name], &[])).is_err(),
                "{name}"
            );
        }
        for names in [["a", "a"], ["b", "a"]] {
            assert!(Directory::read(&with_helpers(&names, &[])).is_err());
        }
        let names = (0..=MAX_HELPERS)
            .map(|i| std::format!("h{i:02}"))
            .collect::<Vec<_>>();
        let names = names.iter().map(|s| s.as_str()).collect::<Vec<_>>();
        assert!(Directory::read(&with_helpers(&names[..MAX_HELPERS], &[])).is_ok());
        assert!(Directory::read(&with_helpers(&names, &[])).is_err());
    }

    #[test]
    fn helpers_cannot_replace_the_last_library_or_smuggle_other_record_types() {
        let v = with_helpers(&["a", "helper"], &[]);
        let d = Directory::read(&v).unwrap();
        for pos in d.helpers().map(|m| m.bytes.start) {
            for wrong_magic in [LIBRARY, b"\x7fELF\x02\x01\x01\0", &MAGIC] {
                let mut bad = v.clone();
                bad[pos..pos + 8].copy_from_slice(wrong_magic);
                assert!(Directory::read(&bad).is_err());
            }
        }
        let mut no_lib = sample(&["test", LINKER, "helper"]);
        let pos = no_lib.len() - 64;
        no_lib[pos..pos + 8].copy_from_slice(PROGRAM);
        assert!(Directory::read(&no_lib).is_err());
        let mut misplaced = with_helpers(&["a", "late.so"], &[]);
        let pos = misplaced.len() - 64;
        misplaced[pos..pos + 8].copy_from_slice(LIBRARY);
        assert!(Directory::read(&misplaced).is_err());
    }

    #[test]
    fn private_libraries_require_an_owned_code_path_and_unambiguous_parents() {
        let name = "/opt/test/widgets/common.so";
        let v = sample(&["test", LINKER, name, "libc.so.6"]);
        let dir = Directory::read(&v).unwrap();
        assert_eq!(dir.libraries().next().unwrap().name, name);
        assert_eq!(dir.resources().len(), 0);
        for bad in [
            "/opt/else/widgets/common.so",
            "/opt/test/test/one.so",
            "/opt/test/../a.so",
            "/usr/lib/a.so",
            "widgets/common.so",
            "/opt/test/sub//x.so",
            "/opt/test/ignored.pak",
            "/opt/test/ld-linux-x86-64.so.2",
            "/opt/test/-a/lib.so",
            "/opt/test/lib.so.",
            "/opt/test/.a/one.so",
        ] {
            assert!(!private_library_path("test", bad), "{bad}");
            assert!(
                Directory::read(&sample(&["test", LINKER, bad])).is_err(),
                "{bad}"
            );
        }
        for pair in [
            [name, name],
            ["libc.so.6", name],
            [name, "/opt/test/widgets/common.so/sub.so"],
        ] {
            assert!(Directory::read(&sample(&["test", LINKER, pair[0], pair[1]])).is_err());
        }

        let mixed = |helpers: &[&str], extra: &str| {
            let mut bytes = with_helpers(
                helpers,
                &[
                    ("/etc/fonts/a", b"font"),
                    (extra, b"file"),
                    ("/usr/share/icon", b"icon"),
                ],
            );
            let old = Directory::read(&bytes).unwrap().libraries().next().unwrap();
            let start = old.bytes.start - old.name.len() - 8;
            let mut replacement = (name.len() as u32).to_le_bytes().to_vec();
            replacement.extend_from_slice(&64u32.to_le_bytes());
            replacement.extend_from_slice(name.as_bytes());
            bytes.splice(start..old.bytes.start, replacement);
            let len = bytes.len() as u32;
            bytes[8..12].copy_from_slice(&len.to_le_bytes());
            bytes
        };
        for data in [
            "/opt/test/widgets",
            name,
            "/opt/test/widgets/common.so/icon",
        ] {
            assert!(Directory::read(&mixed(&[], data)).is_err(), "{data}");
        }
        let sibling = "/opt/test/widgets/common.so.cfg";
        assert!(Directory::read(&mixed(&["handler"], sibling)).is_ok());
        assert!(Directory::read(&mixed(&["widgets"], "/opt/test/cfg")).is_err());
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
