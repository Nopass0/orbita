//! Read only the data member of an already authenticated binary package.
//! The control archive is skipped in full. Maintainer scripts are never run.
//! The ar format here is the version 2.0 subset documented by deb(5).
use crate::store::Store;
use std::io::{self, BufReader, Read};

struct Member {
    kind: String,
    size: u64,
}

fn header(input: &mut impl Read) -> Result<Member, String> {
    let mut block = [0u8; 60];
    input
        .read_exact(&mut block)
        .map_err(|_| "short ar header")?;
    if block[58..] != *b"\x60\n" {
        return Err("invalid ar trailer".into());
    }
    let kind = std::str::from_utf8(&block[..16])
        .map_err(|_| "invalid ar member name")?
        .trim_end()
        .trim_end_matches('/')
        .to_owned();
    let size = std::str::from_utf8(&block[48..58])
        .ok()
        .and_then(|field| field.trim_end().parse::<u64>().ok())
        .filter(|size| *size <= 160 << 20)
        .ok_or("invalid ar size")?;
    Ok(Member { kind, size })
}

/// Read a verified Debian package into the same private tree as the ELF.
pub(super) fn unpack(fs: &mut Store, input: impl Read) -> Result<(), String> {
    unpack_bounded(fs, input, 64 << 10)
}

/// The pinned Chrome archive declares a 256 MiB LZMA2 dictionary. Keep the
/// larger bound local to that artifact and account for decoder bookkeeping.
/// Uncompressed tar and per-file bounds remain unchanged.
pub(super) fn unpack_chrome(fs: &mut Store, input: impl Read) -> Result<(), String> {
    unpack_bounded(fs, input, lzma_rust2::lzma2_get_memory_usage(256 << 20))
}

fn unpack_bounded(fs: &mut Store, mut input: impl Read, budget_kib: u32) -> Result<(), String> {
    let mut magic = [0u8; 8];
    input.read_exact(&mut magic).map_err(|_| "short ar magic")?;
    if &magic != b"!<arch>\n" {
        return Err("invalid ar magic".into());
    }
    let version = header(&mut input)?;
    let mut value = [0u8; 4];
    if version.kind != "debian-binary"
        || version.size != 4
        || input.read_exact(&mut value).is_err()
        || &value != b"2.0\n"
    {
        return Err("expected Debian binary package 2.0".into());
    }
    let control = header(&mut input)?;
    if !matches!(
        control.kind.as_str(),
        "control.tar" | "control.tar.gz" | "control.tar.xz" | "control.tar.zst"
    ) {
        return Err("expected Debian control member".into());
    }
    let skip = control.size + control.size % 2;
    if io::copy(&mut input.by_ref().take(skip), &mut io::sink()).map_err(|e| e.to_string())? != skip
    {
        return Err("short Debian control member".into());
    }
    let data = header(&mut input)?;
    let mut body = input.take(data.size);
    match data.kind.as_str() {
        "data.tar.xz" => {
            // Limit the LZMA dictionary independently of the uncompressed tar budget.
            let decoder = lzma_rust2::XzReader::new_mem_limit(&mut body, false, budget_kib);
            fs.tar(BufReader::with_capacity(65536, decoder))?;
        }
        "data.tar.gz" => fs.archive(&mut body)?,
        "data.tar" => fs.tar(&mut body)?,
        _ => return Err("unsupported Debian data member".into()),
    }
    if body.limit() != 0 {
        return Err("short Debian data member".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(out: &mut Vec<u8>, name: &str, data: &[u8]) {
        let header = format!(
            "{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}\x60\n",
            0,
            0,
            0,
            100644,
            data.len()
        );
        assert_eq!(header.len(), 60);
        out.extend_from_slice(header.as_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 != 0 {
            out.push(b'\n');
        }
    }

    fn package(kind: &str, data: &[u8]) -> Vec<u8> {
        let mut out = b"!<arch>\n".to_vec();
        member(&mut out, "debian-binary/", b"2.0\n");
        member(&mut out, "control.tar.xz", b"ignored");
        member(&mut out, kind, data);
        out
    }

    // XZ-compressed ustar containing ./usr/bin/answer, two bytes, then EOF.
    const XZ: &[u8] = &[
        253, 55, 122, 88, 90, 0, 0, 4, 230, 214, 180, 70, 2, 0, 33, 1, 22, 0, 0, 0, 116, 47, 229,
        163, 224, 7, 255, 0, 73, 93, 0, 23, 11, 203, 39, 137, 242, 237, 8, 4, 240, 120, 232, 53,
        61, 166, 95, 64, 182, 32, 126, 14, 92, 134, 44, 242, 154, 143, 139, 228, 153, 126, 218,
        196, 21, 11, 89, 158, 85, 48, 19, 189, 38, 9, 235, 235, 226, 55, 147, 215, 49, 168, 72,
        239, 229, 243, 37, 41, 158, 240, 239, 151, 140, 255, 77, 255, 81, 92, 243, 137, 110, 28,
        64, 128, 0, 0, 0, 0, 101, 68, 246, 145, 151, 205, 109, 155, 0, 1, 101, 128, 16, 0, 0, 0,
        57, 173, 147, 122, 177, 196, 103, 251, 2, 0, 0, 0, 0, 4, 89, 90,
    ];

    #[test]
    fn skips_odd_control_member_and_requires_complete_data() {
        let mut tar = Vec::new();
        lzma_rust2::XzReader::new(XZ, false)
            .read_to_end(&mut tar)
            .unwrap();
        let blob = package("data.tar", &tar);
        unpack(&mut Store::new(), blob.as_slice()).unwrap();
        for len in [
            0,
            7,
            8,
            68,
            70,
            80,
            140,
            200,
            blob.len() - 512,
            blob.len() - 1,
        ] {
            assert!(unpack(&mut Store::new(), &blob[..len]).is_err());
        }
        assert!(unpack(&mut Store::new(), package("data.tar.xx", &[]).as_slice()).is_err());
    }

    #[test]
    fn xz_data_member_decodes_file_but_skips_control() {
        let mut fs = Store::new();
        unpack(&mut fs, package("data.tar.xz", XZ).as_slice()).unwrap();
        assert_eq!(&**fs.file("/usr/bin/answer").unwrap(), b"42");
        assert!(unpack(&mut fs, package("data.tar", &[0; 1024]).as_slice()).is_err());
    }

    #[test]
    fn rejects_unknown_version_bad_trailer_and_damaged_xz() {
        for at in [0, 15, 66, 68] {
            let mut blob = package("data.tar", &[0; 1024]);
            blob[at] = 0xff;
            assert!(unpack(&mut Store::new(), blob.as_slice()).is_err());
        }
        let broken = package("data.tar.xz", b"not compressed");
        assert!(unpack(&mut Store::new(), broken.as_slice()).is_err());
    }
}
