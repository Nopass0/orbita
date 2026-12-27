//! Build just the optional offline desktop volume. Reject malformed input
//! before reading its contents, and bound the preparation process output.
mod desktop;
pub(crate) use desktop::read_editor;
use std::{
    fs::File,
    io::{self, Error, Read, Write},
    path::Path,
    process::Stdio,
};

const LIMIT: u64 = (384 << 20) + (64 << 10);

fn receive(reader: impl Read, expected: u64) -> io::Result<Vec<u8>> {
    if !(512..=LIMIT).contains(&expected) {
        return Err(Error::other("invalid prepared size"));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(expected as usize + 1)
        .map_err(Error::other)?;
    reader.take(expected + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != expected || !bytes.starts_with(b"ORBRDY01") {
        return Err(Error::other("short or invalid prepared output"));
    }
    Ok(bytes)
}

pub(super) fn prepare(root: &Path, path: &Path, direct: bool) -> io::Result<Vec<u8>> {
    let editor = direct.then(|| desktop::read_editor(root)).transpose()?;
    let source = File::open(path)?;
    let meta = source.metadata()?;
    if !meta.is_file() || !(10..=super::PROFILE_LIMIT).contains(&meta.len()) {
        return Err(Error::other(
            "expected one desktop .tgz file within the profile limit",
        ));
    }
    let pin = std::fs::read_to_string(root.join("crates/orbita-linux-abi/profiles/telegram.lock"))?;
    let raw = pin
        .split_whitespace()
        .next()
        .and_then(|n| n.parse::<u64>().ok())
        .filter(|n| (512..=384 << 20).contains(n))
        .ok_or_else(|| Error::other("invalid prepared image pin"))?;
    let expected = raw + 48 + raw.div_ceil(256 << 10) * 32;
    let mut child = super::python_host::command()
        .map_err(Error::other)?
        .arg("-B")
        .arg(root.join("scripts/elf_ready.py"))
        .stdin(Stdio::from(source))
        .stdout(Stdio::piped())
        .spawn()?;
    let bytes = receive(child.stdout.take().unwrap(), expected);
    if !child.wait()?.success() {
        return Err(Error::other("prepared profile rejected"));
    }
    let mut bytes = bytes?;
    if let Some(editor) = editor {
        desktop::convert(&mut bytes, &pin, &editor)?;
    }
    Ok(bytes)
}

/// Export the identical pinned volume used on the development disk to a
/// new file. The Live builder stores it beside the boot program.
pub(super) fn export(root: &Path, archive: &Path, output: &Path) -> io::Result<()> {
    let bytes = prepare(root, archive, true)?;
    let mut file = File::create_new(output)?;
    file.write_all(&bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_bounded_response_can_be_packaged() {
        let mut frame = vec![0; 512];
        assert!(receive(frame.as_slice(), 512).is_err());
        frame[..8].copy_from_slice(b"ORBRDY01");
        assert_eq!(receive(frame.as_slice(), 512).unwrap(), frame);
        assert!(receive(&frame[..511], 512).is_err());
        frame.push(0);
        assert!(receive(frame.as_slice(), 512).is_err());
        assert!(receive(&[][..], LIMIT + 1).is_err());
    }
}
