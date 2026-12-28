//! Host-only checks for the embedded, unprivileged reader. No assembler,
//! downloader or target-side package is required to build or boot this mode.
use sha2::{Digest, Sha256};
use std::path::Path;

#[path = "../../orbita-compat/src/native/image/source/pin.rs"]
mod pin;

const SOURCE: &str = include_str!("../../../scripts/fixtures/source-command/reader.S");
const HEX: &str = include_str!("../../../scripts/fixtures/source-command/reader.orbimg.hex");
const SOURCE_SHA256: &str = "2cb4f751a5b06e02b039e70701806c5226ce915c0fa834b32c68797fbfccf1c2";

fn verified(source: &str, hex: &str) -> Option<[u8; 1695]> {
    // Git may check out text as CRLF on a Windows builder.
    let source = source.replace("\r\n", "\n");
    if format!("{:x}", Sha256::digest(source.as_bytes())) != SOURCE_SHA256 {
        return None;
    }
    let mut image = [0; 1695];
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
    let digest: [u8; 32] = Sha256::digest(image).into();
    (lines.next().is_none() && digest == pin::READER_DIGEST).then_some(image)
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
    let bytes = verified(SOURCE, HEX).expect("pinned reader or assembly source changed");
    std::fs::write(out.join("source-reader.orbimg"), bytes).expect("stage pinned reader");
}

#[cfg(test)]
mod tests {
    use super::*;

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
