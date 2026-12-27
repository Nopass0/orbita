//! Write the native desktop mappings into a private, already unpacked copy.
//! The table authenticates the whole original volume before a tar size or
//! name can select a target. A second pin authenticates the installed image.
use sha2::{Digest, Sha256};
use std::io::{self, Error, Read};
use std::path::Path;

const BLOCK: usize = 256 << 10;
const HEADER: usize = 48;
const PIN: &str = include_str!("../../../orbita-linux-abi/profiles/telegram-desktop.lock");
const EDITOR: &str = include_str!("../../../orbita-linux-abi/profiles/rtld.lock");
const LIBRARIES: usize = 384;
const PROGRAMS: [&[u8]; 4] = [
    b"./usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2",
    b"Telegram/TelegramHelpers/TelegramWidgetHelper",
    b"Telegram/Updater",
    b"Telegram/Telegram",
];

fn pin(table: &[u8], n: usize) -> String {
    format!("{n} {:x}", Sha256::digest(table))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Member {
    Editor,
    Program,
    Library,
}

fn editor(input: impl Read, expected: &str) -> io::Result<Vec<u8>> {
    let (size, digest) = expected
        .trim()
        .split_once(' ')
        .ok_or_else(|| Error::other("invalid linker pin"))?;
    let size = size
        .parse::<usize>()
        .ok()
        .filter(|n| (64..=1 << 20).contains(n))
        .ok_or_else(|| Error::other("invalid linker size"))?;
    let mut bytes = Vec::with_capacity(size + 1);
    input.take(size as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() != size || format!("{:x}", Sha256::digest(&bytes)) != digest {
        return Err(Error::other("unexpected Orbita linker build"));
    }
    Ok(bytes)
}

pub(super) fn read_editor(root: &Path) -> io::Result<Vec<u8>> {
    let path = root.join("target/orbita-rtld/ld-orbita.so");
    let file = std::fs::File::open(&path).map_err(|e| {
        Error::other(format!(
            "{}: {e}. Build the Orbita linker with scripts/build-orbita-rtld.py",
            path.display()
        ))
    })?;
    if !file.metadata()?.is_file() {
        return Err(Error::other("expected regular Orbita linker file"));
    }
    editor(file, EDITOR)
}

fn visit(
    mut body: &mut [u8],
    mut import: impl FnMut(Member, &mut [u8]) -> io::Result<()>,
) -> io::Result<usize> {
    let mut libraries = 0;
    let mut found = [false; PROGRAMS.len()];
    while !body.is_empty() {
        let (header, rest) = body
            .split_at_mut_checked(512)
            .ok_or_else(|| Error::other("short tar block"))?;
        body = rest;
        if header.iter().all(|b| *b == 0) {
            continue;
        }
        let size = std::str::from_utf8(&header[124..136])
            .ok()
            .and_then(|s| {
                usize::from_str_radix(s.trim_end_matches(['\0', ' ']).trim_start(), 8).ok()
            })
            .filter(|n| *n <= body.len())
            .ok_or_else(|| Error::other("bad tar length"))?;
        let (data, rest) = body
            .split_at_mut_checked(size.next_multiple_of(512))
            .ok_or_else(|| Error::other("short tar member"))?;
        body = rest;
        let name = header[..100].split(|b| *b == 0).next().unwrap();
        if let Some(i) = PROGRAMS.iter().position(|p| *p == name) {
            if found[i] || !matches!(header[156], 0 | b'0') {
                return Err(Error::other("duplicate or non-file desktop member"));
            }
            import(
                if i == 0 {
                    Member::Editor
                } else {
                    Member::Program
                },
                &mut data[..size],
            )?;
            found[i] = true;
        } else if data[..size].starts_with(b"\x7fELF") {
            if !matches!(header[156], 0 | b'0') {
                return Err(Error::other("non-file library"));
            }
            import(Member::Library, &mut data[..size])?;
            libraries += 1;
        }
    }
    if !found.iter().all(|present| *present) {
        return Err(Error::other("missing desktop program"));
    }
    Ok(libraries)
}

pub(super) fn convert(volume: &mut [u8], original: &str, linker: &[u8]) -> io::Result<()> {
    if !volume.starts_with(b"ORBRDY01") || volume.len() < HEADER {
        return Err(Error::other("missing desktop image header"));
    }
    let raw = u64::from_le_bytes(volume[8..16].try_into().unwrap());
    if !(512..=384 << 20).contains(&raw) || !raw.is_multiple_of(512) {
        return Err(Error::other("invalid desktop payload size"));
    }
    let size = raw as usize;
    let first = HEADER + size.div_ceil(BLOCK) * 32;
    if volume.len() != first + size {
        return Err(Error::other("inconsistent desktop image size"));
    }
    let (table, body) = volume.split_at_mut(first);
    if original.trim() != pin(table, size)
        || table[HEADER..]
            .chunks_exact(32)
            .zip(body.chunks(BLOCK))
            .any(|(hash, data)| hash != &Sha256::digest(data)[..])
    {
        return Err(Error::other("desktop source integrity check failed"));
    }
    let converted = visit(body, |kind, file| {
        use orbita_linux_abi::image::{import_library, import_member, validate_library};
        if kind == Member::Library {
            import_library(file).map_err(Error::other)?;
            return validate_library(file).map_err(Error::other);
        }
        if kind == Member::Editor {
            if linker.len() > file.len() {
                return Err(Error::other("Orbita linker exceeds its slot"));
            }
            file[..linker.len()].copy_from_slice(linker);
            file[linker.len()..].fill(0);
        }
        import_member(file).map_err(Error::other)
    })?;
    if converted != LIBRARIES {
        return Err(Error::other("unexpected library set"));
    }

    for (hash, data) in table[HEADER..].chunks_exact_mut(32).zip(body.chunks(BLOCK)) {
        hash.copy_from_slice(&Sha256::digest(data));
    }
    if PIN.trim() != pin(table, size) {
        return Err(Error::other("native desktop integrity check failed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(name: &[u8], kind: u8, size: usize) -> Vec<u8> {
        let mut bytes = vec![0; 512 + size.next_multiple_of(512)];
        bytes[..name.len()].copy_from_slice(name);
        bytes[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
        bytes[156] = kind;
        bytes[512..512 + size].fill(42);
        bytes
    }

    #[test]
    fn only_the_four_regular_programs_are_imported_across_concatenated_archives() {
        let mut body = member(b"usr/lib/other", b'0', 13);
        let prefix = body.clone();
        for program in PROGRAMS {
            body.extend([0; 1024]);
            body.extend(member(program, b'0', 3));
        }
        let mut seen = 0;
        visit(&mut body, |kind, bytes| {
            assert_eq!(
                kind,
                if seen == 0 {
                    Member::Editor
                } else {
                    Member::Program
                }
            );
            assert_eq!(bytes, [42; 3]);
            seen += 1;
            bytes[0] = 77;
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, 4);
        assert!(body.starts_with(&prefix));
        body.extend(member(PROGRAMS[2], b'0', 3));
        assert!(visit(&mut body, |_, _| Ok(())).is_err());
    }

    #[test]
    fn library_detection_uses_member_content_and_rejects_non_files() {
        let mut tree = Vec::new();
        for p in PROGRAMS {
            tree.extend(member(p, b'0', 1));
        }
        let mut lib = member(b"bin/strange", b'0', 4);
        lib[512..516].copy_from_slice(b"\x7fELF");
        tree.extend_from_slice(&lib);
        tree.extend(member(b"/usr/lib/not-really.so", b'0', 4));
        let mut count = 0;
        assert_eq!(
            visit(&mut tree, |kind, file| {
                if kind == Member::Library {
                    assert_eq!(file, b"\x7fELF");
                    count += 1;
                }
                Ok(())
            })
            .unwrap(),
            1
        );
        assert_eq!(count, 1);
        lib[156] = b'2';
        tree.extend_from_slice(&lib);
        assert!(visit(&mut tree, |_, _| Ok(())).is_err());
    }

    #[test]
    fn editor_is_pinned_before_conversion_and_reads_are_bounded() {
        let mut data = [9; 65];
        let digest = pin(&data[..64], 64);
        assert_eq!(editor(&data[..64], &digest).unwrap(), data[..64]);
        assert!(editor(&data[..], &digest).is_err());
        assert!(editor(&data[..63], &digest).is_err());
        data[8] = 7;
        assert!(editor(&data[..64], &digest).is_err());
        assert!(editor(&data[..], "1000000000 abcd").is_err());
    }

    #[test]
    fn truncated_headers_links_and_tampered_bodies_fail_before_import() {
        for mut bad in [
            vec![0; 1],
            vec![0; 512],
            member(PROGRAMS[1], b'2', 0),
            member(PROGRAMS[0], b'0', 100)[..612].to_vec(),
        ] {
            assert!(visit(&mut bad, |_, _| panic!("unexpected import")).is_err());
        }
        let mut volume = b"ORBRDY01".to_vec();
        volume.extend_from_slice(&512u64.to_le_bytes());
        volume.extend_from_slice(&[0; 64]);
        let original = pin(&volume, 512);
        volume.extend_from_slice(&[1; 512]);
        assert_eq!(
            convert(&mut volume, &original, &[])
                .unwrap_err()
                .to_string(),
            "desktop source integrity check failed"
        );
    }
}
