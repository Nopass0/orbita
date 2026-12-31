//! Host-only checks for the embedded, unprivileged reader. No assembler,
//! downloader or target-side package is required to build or boot this mode.
use sha2::{Digest, Sha256};
use std::path::Path;

#[path = "../../orbita-compat/src/native/image/source/pin.rs"]
mod pin;
#[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
#[path = "../../orbita-compat/src/native/image/source/desktop_pin.rs"]
mod desktop_pin;

#[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
const LARGE: &str = include_str!("../../../scripts/fixtures/source-command/desktop-reader.orbimg.hex");

#[cfg(feature = "desktop-usb-origin")]
const ORIGIN: &str = include_str!("../../../scripts/fixtures/source-command/origin-reader.orbimg.hex");
#[cfg(feature = "desktop-usb-origin")]
const ORIGIN_DIGEST: [u8; 32] = [
    0x73, 0x15, 0x8f, 0x59, 0x18, 0xc3, 0xb7, 0x26,
    0x73, 0x32, 0x57, 0x5e, 0x45, 0x9c, 0x5d, 0xea,
    0xde, 0x6c, 0xfc, 0x7a, 0x22, 0xf8, 0x18, 0xca,
    0xf1, 0x6f, 0xbc, 0xb1, 0x10, 0x65, 0x0f, 0x1a,
];

const SOURCE: &str = include_str!("../../../scripts/fixtures/source-command/reader.S");
const HEX: &str = include_str!("../../../scripts/fixtures/source-command/reader.orbimg.hex");
const SOURCE_SHA256: &str = "bf7179643e162dbe3b960a306ab66bdb5f4c04bf459a8f78fd2a2634a026532f";

fn verified(source: &str, hex: &str) -> Option<[u8; pin::READER_BYTES]> {
    check(source, hex, pin::READER_DIGEST)
}

fn check<const N: usize>(source: &str, hex: &str, digest: [u8; 32]) -> Option<[u8; N]> {
    // Git may check out text as CRLF on a Windows builder.
    let source = source.replace("\r\n", "\n");
    if format!("{:x}", Sha256::digest(source.as_bytes())) != SOURCE_SHA256 {
        return None;
    }
    let mut image = [0; N];
    let hex = hex.replace("\r\n", "\n");
    let mut lines = hex.strip_suffix('\n')?.split('\n');
    for chunk in image.chunks_mut(32) {
        let line = lines.next()?;
        if line.len() != chunk.len() * 2
            || !line.bytes().all(|x| matches!(x, b'0'..=b'9' | b'a'..=b'f'))
        {
            return None;
        }
        for (i, byte) in chunk.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&line[i * 2..i * 2 + 2], 16).ok()?;
        }
    }
    let actual: [u8; 32] = Sha256::digest(image).into();
    (lines.next().is_none() && digest == actual).then_some(image)
}

pub(super) fn stage(out: &Path) {
    for file in [
        "build/source_reader.rs",
        "../orbita-compat/src/native/image/source/pin.rs",
        "../../scripts/fixtures/source-command/reader.S",
        "../../scripts/fixtures/source-command/reader.orbimg.hex",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    #[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
    {
        println!("cargo:rerun-if-changed=../orbita-compat/src/native/image/source/desktop_pin.rs");
        println!("cargo:rerun-if-changed=../../scripts/fixtures/source-command/desktop-reader.orbimg.hex");
        let desktop = check::<4116>(SOURCE, LARGE, desktop_pin::DESKTOP_READER_DIGEST)
            .expect("desktop reader or assembly source changed");
        std::fs::write(out.join("desktop-reader.orbimg"), desktop).expect("stage pinned desktop reader");
    }
    #[cfg(feature = "desktop-usb-origin")]
    {
        println!("cargo:rerun-if-changed=../../scripts/fixtures/source-command/origin-reader.orbimg.hex");
        let image = check::<3921>(SOURCE, ORIGIN, ORIGIN_DIGEST).expect("private library reader changed");
        std::fs::write(out.join("origin-reader.orbimg"), image).expect("stage pinned origin reader");
    }
    let bytes = verified(SOURCE, HEX).expect("pinned reader or assembly source changed");
    std::fs::write(out.join("source-reader.orbimg"), bytes).expect("stage pinned reader");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
    #[test]
    fn desktop_reader_cannot_be_swapped_for_a_command_reader() {
        let id = desktop_pin::DESKTOP_READER_DIGEST;
        let image = check::<4116>(SOURCE, LARGE, id).unwrap();
        assert_eq!(&image[..8], b"ORBIMG\x02\x01");
        assert!(check::<4116>(SOURCE, LARGE, pin::READER_DIGEST).is_none());
        assert!(check::<{ pin::READER_BYTES }>(SOURCE, HEX, id).is_none());
        assert!(verified(SOURCE, LARGE).is_none());
    }

    #[cfg(feature = "desktop-usb-origin")]
    #[test]
    fn origin_reader_has_an_independent_code_pin() {
        assert!(check::<3921>(SOURCE, ORIGIN, ORIGIN_DIGEST).is_some());
        assert!(check::<3921>(SOURCE, ORIGIN, pin::READER_DIGEST).is_none());
        assert!(check::<4116>(SOURCE, LARGE, ORIGIN_DIGEST).is_none());
        assert!(check::<3921>(SOURCE, ORIGIN, desktop_pin::DESKTOP_READER_DIGEST).is_none());
    }

    #[test]
    fn exact_bytes_on_lf_and_crlf_hosts() {
        let source = SOURCE.replace("\r\n", "\n");
        let hex = HEX.replace("\r\n", "\n");
        let image = verified(&source, &hex).unwrap();
        let crlf = |s: &str| s.replace('\n', "\r\n");
        assert_eq!(verified(&crlf(&source), &crlf(&hex)), Some(image));
        assert_eq!(&image[..8], b"ORBIMG\x02\x01");
        assert!(verified(&format!("{source} "), &hex).is_none());
        for bad in [
            hex.replacen("4f", "4e", 1),
            hex.replacen("4f", "4F", 1),
            hex.replacen("4f", "À", 1),
            hex.replacen("4f", "00", 1),
            hex[..hex.len() - 1].to_owned(),
            format!("{hex}\n"),
            format!("{hex}00\n"),
            hex.replace('\n', ""),
        ] {
            assert!(verified(&source, &bad).is_none());
        }
    }
}
