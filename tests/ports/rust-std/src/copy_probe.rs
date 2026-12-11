//! Exercise the existing File PAL through the ordinary std I/O copy loop.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

const TOTAL: usize = 12_311;
const START: usize = 37;
const FIRST: usize = 5_137;
const PREFIX: &[u8] = b"copy:\0";

fn sample(offset: usize) -> u8 {
    (offset.wrapping_mul(131).wrapping_add(offset / 13)) as u8
}

fn verify_copy(source: &Path, destination: &Path) -> io::Result<()> {
    assert!(!fs::exists(source)? && !fs::exists(destination)?);
    let mut original = File::create(source)?;
    let mut scratch = [0u8; 509];
    for offset in (0..TOTAL).step_by(scratch.len()) {
        let used = (TOTAL - offset).min(scratch.len());
        for (i, slot) in scratch[..used].iter_mut().enumerate() {
            *slot = sample(offset + i);
        }
        original.write_all(&scratch[..used])?;
    }
    drop(original);

    let mut reader = File::open(source)?;
    assert_eq!(reader.seek(SeekFrom::Start(START as u64))?, START as u64);
    let mut writer = File::create(destination)?;
    writer.write_all(PREFIX)?;
    assert_eq!(io::copy(&mut (&mut reader).take(FIRST as u64), &mut writer)?, FIRST as u64);
    assert_eq!(reader.stream_position()?, (START + FIRST) as u64);
    assert_eq!(
        io::copy(&mut reader, &mut writer)?,
        (TOTAL - START - FIRST) as u64,
    );
    assert_eq!(io::copy(&mut reader, &mut writer)?, 0);
    assert_eq!(reader.stream_position()?, TOTAL as u64);
    drop(writer);

    let mut readback = File::open(destination)?;
    let mut prefix = [0; PREFIX.len()];
    readback.read_exact(&mut prefix)?;
    assert_eq!(&prefix, PREFIX);
    for offset in (START..TOTAL).step_by(scratch.len()) {
        let used = (TOTAL - offset).min(scratch.len());
        readback.read_exact(&mut scratch[..used])?;
        for (i, actual) in scratch[..used].iter().enumerate() {
            assert_eq!(*actual, sample(offset + i), "copied byte {}", offset + i);
        }
    }
    assert_eq!(readback.read(&mut scratch)?, 0);
    Ok(())
}

/// Verify a ranged copy followed by ordinary copy, exact bytes and EOF.
pub fn verify() -> io::Result<()> {
    verify_copy(
        Path::new("/home/upstream-std-copy-in.bin"),
        Path::new("/home/upstream-std-copy-out.bin"),
    )?;
    println!("upstream std: io::copy preserved ranges and exact binary bytes");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_with_disposable_host_paths() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("orbita-std-copy-{}", std::process::id()));
        fs::create_dir(&path)?;
        let result = verify_copy(&path.join("in.bin"), &path.join("out.bin"));
        fs::remove_dir_all(path)?;
        result
    }
}
