//! Exercise the existing File PAL through the ordinary std I/O copy loop.

use std::fs::{self, File};
use std::io::{self, IoSlice, IoSliceMut, Read, Seek, SeekFrom, Write};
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

/// Verify that a real read error after a short first stream is not EOF and
/// does not undo the binary prefix already copied to the output.
fn verify_chain_failure(input: &Path, restricted: &Path, output: &Path) -> io::Result<()> {
    let marker = b"first\0\xff";
    fs::write(input, marker)?;
    let mut denied = File::create(restricted)?;
    denied.write_all(b"restricted")?;
    let expected = denied.read(&mut [0]).unwrap_err().kind();
    let mut chained = File::open(input)?.chain(denied);
    let mut output_file = File::create(output)?;
    output_file.write_all(b"pre:")?;
    assert_eq!(io::copy(&mut chained, &mut output_file).unwrap_err().kind(), expected);
    drop(output_file);
    assert_eq!(fs::read(output)?, b"pre:first\0\xff");
    Ok(())
}

/// Verify short vectored reads preserve buffer order, unread sentinels and EOF.
fn verify_read_vectors(input: &Path) -> io::Result<()> {
    let mut file = File::open(input)?;
    let mut first = [0xaa; 4];
    let mut second = [0xbb; 8];
    let mut empty = [];
    let count = file.read_vectored(&mut [
        IoSliceMut::new(&mut empty), IoSliceMut::new(&mut first), IoSliceMut::new(&mut second),
    ])?;
    assert!((4..=7).contains(&count));
    assert_eq!(&first, b"firs");
    assert_eq!(&second[..count - 4], &b"t\0\xff"[..count - 4]);
    assert!(second[count - 4..].iter().all(|&n| n == 0xbb));
    assert_eq!(file.stream_position()?, count as u64);

    file.seek(SeekFrom::End(-1))?;
    second.fill(0xbb);
    assert_eq!(file.read_vectored(&mut [IoSliceMut::new(&mut second)])?, 1);
    assert_eq!(second, [0xff, 0xbb, 0xbb, 0xbb, 0xbb, 0xbb, 0xbb, 0xbb]);
    assert_eq!(file.read_vectored(&mut [IoSliceMut::new(&mut second)])?, 0);
    assert_eq!(second[0], 0xff);
    assert_eq!(file.stream_position()?, 7);
    Ok(())
}

/// Write the whole vector even on a PAL that accepts only one slice per call.
fn verify_write_vectors(path: &Path) -> io::Result<()> {
    const PREFIX: &[u8] = b"prefix:";
    const SUFFIX: &[u8] = b":suffix";
    let mut file = File::create(path)?;
    file.write_all(PREFIX)?;
    let mut buffers = [
        IoSlice::new(b""),
        IoSlice::new(b"one\0"),
        IoSlice::new(b""),
        IoSlice::new(b"two\xff"),
        IoSlice::new(b"last"),
    ];
    let mut remaining = buffers.as_mut_slice();
    let mut total = 0;
    while !remaining.is_empty() {
        let count = file.write_vectored(remaining)?;
        assert!((1..=12 - total).contains(&count));
        total += count;
        IoSlice::advance_slices(&mut remaining, count);
        assert_eq!(file.stream_position()?, (PREFIX.len() + total) as u64);
    }
    assert_eq!(total, 12);
    assert_eq!(file.write_vectored(&[IoSlice::new(b""), IoSlice::new(b"")])?, 0);
    assert_eq!(file.stream_position()?, (PREFIX.len() + total) as u64);
    file.write_all(SUFFIX)?;
    drop(file);
    assert_eq!(fs::read(path)?, b"prefix:one\0two\xfflast:suffix");
    Ok(())
}

/// Verify ranged and ordinary copy, propagation of a guest access error,
/// partial output, and byte-accurate vectored read fallback.
pub fn verify() -> io::Result<()> {
    verify_copy(
        Path::new("/home/upstream-std-copy-in.bin"),
        Path::new("/home/upstream-std-copy-out.bin"),
    )?;
    println!("upstream std: io::copy preserved ranges and exact binary bytes");
    const FIRST: &str = "/home/upstream-std-chain-first.bin";
    verify_chain_failure(
        Path::new(FIRST),
        Path::new("/home/upstream-std-chain-restricted.bin"),
        Path::new("/home/upstream-std-chain-output.bin"),
    )?;
    verify_read_vectors(Path::new(FIRST))?;
    println!("upstream std: chained I/O preserved a partial write, read errors and vector bounds");
    verify_write_vectors(Path::new("/home/upstream-std-write-vectors.bin"))?;
    println!("upstream std: write_vectored preserved order, exact bytes and cursor");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_with_disposable_host_paths() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("orbita-std-copy-{}", std::process::id()));
        fs::create_dir(&path)?;
        let result = (|| {
            verify_copy(&path.join("in.bin"), &path.join("out.bin"))?;
            verify_chain_failure(&path.join("first.bin"), &path.join("denied.bin"), &path.join("partial.bin"))?;
            verify_read_vectors(&path.join("first.bin"))?;
            verify_write_vectors(&path.join("write-vectors.bin"))
        })();
        fs::remove_dir_all(path)?;
        result
    }
}
