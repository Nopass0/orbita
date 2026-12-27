//! Write the native desktop mappings into a private, already unpacked copy.
//! The table authenticates the whole original volume before a tar size or
//! name can select a target. A second pin authenticates the installed image.
use sha2::{Digest, Sha256};
use std::io::{self, Error};

const BLOCK: usize = 256 << 10;
const HEADER: usize = 48;
const PIN: &str = include_str!("../../../orbita-linux-abi/profiles/telegram-desktop.lock");
const PROGRAMS: [&[u8]; 4] = [
    b"./usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2",
    b"Telegram/TelegramHelpers/TelegramWidgetHelper",
    b"Telegram/Updater",
    b"Telegram/Telegram",
];

fn pin(table: &[u8], n: usize) -> String {
    format!("{n} {:x}", Sha256::digest(table))
}

fn visit(
    mut body: &mut [u8],
    mut import: impl FnMut(&mut [u8]) -> io::Result<()>,
) -> io::Result<()> {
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
            import(&mut data[..size])?;
            found[i] = true;
        }
    }
    if !found.iter().all(|present| *present) {
        return Err(Error::other("missing desktop program"));
    }
    Ok(())
}

pub(super) fn convert(volume: &mut [u8], original: &str) -> io::Result<()> {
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
    visit(body, |file| {
        orbita_linux_abi::image::import_member(file).map_err(Error::other)
    })?;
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
        visit(&mut body, |bytes| {
            assert_eq!(bytes, [42; 3]);
            seen += 1;
            bytes[0] = 77;
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, 4);
        assert!(body.starts_with(&prefix));
        body.extend(member(PROGRAMS[2], b'0', 3));
        assert!(visit(&mut body, |_| Ok(())).is_err());
    }

    #[test]
    fn truncated_headers_links_and_tampered_bodies_fail_before_import() {
        for mut bad in [
            vec![0; 1],
            vec![0; 512],
            member(PROGRAMS[1], b'2', 0),
            member(PROGRAMS[0], b'0', 100)[..612].to_vec(),
        ] {
            assert!(visit(&mut bad, |_| panic!("unexpected import")).is_err());
        }
        let mut volume = b"ORBRDY01".to_vec();
        volume.extend_from_slice(&512u64.to_le_bytes());
        volume.extend_from_slice(&[0; 64]);
        let original = pin(&volume, 512);
        volume.extend_from_slice(&[1; 512]);
        assert_eq!(
            convert(&mut volume, &original).unwrap_err().to_string(),
            "desktop source integrity check failed"
        );
    }
}
