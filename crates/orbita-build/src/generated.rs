//! Stable timestamps let Cargo reuse kernels that embed an unchanged package image.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

const CHUNK: usize = 64 * 1024;

fn matches_file<'a>(path: &Path, size: usize, parts: impl Iterator<Item = &'a [u8]>) -> io::Result<bool> {
    let mut input = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    if input.metadata()?.len() != size as u64 {
        return Ok(false);
    }
    // A fixture can exceed 100 MiB. Never allocate a second copy to compare it.
    let mut block = [0; CHUNK];
    for expected in parts.flat_map(|part| part.chunks(CHUNK)) {
        input.read_exact(&mut block[..expected.len()])?;
        if &block[..expected.len()] != expected {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Keep the previous file and its modification time when bytes already match.
pub(crate) fn write_if_changed(path: &Path, data: &[u8]) -> io::Result<()> {
    if !matches_file(path, data.len(), std::iter::once(data))? {
        fs::write(path, data)?;
    }
    Ok(())
}

/// Keep the last bootable image until the replacement has been written.
/// Compare and write sequentially, borrowing the same package buffers.
pub(crate) fn write_image<'a>(
    path: &Path,
    parts: impl Iterator<Item = &'a [u8]> + Clone,
) -> io::Result<()> {
    let size = parts.clone().try_fold(0usize, |n, part| {
        n.checked_add(part.len()).ok_or(io::ErrorKind::InvalidData)
    })?;
    if matches_file(path, size, parts.clone())? {
        return Ok(());
    }
    for slot in 0..64 {
        let temp = path.with_extension(format!("{}.{}.partial", std::process::id(), slot));
        let mut file = match File::create_new(&temp) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let result = (|| {
            for bytes in parts.flat_map(|part| part.chunks(4 * CHUNK)) {
                file.write_all(bytes)?;
            }
            file.flush()?;
            drop(file);
            fs::rename(&temp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        return result;
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    #[test]
    fn streamed_image_preserves_identical_bytes_and_skips_foreign_partial_files() {
        let path = std::env::temp_dir().join(format!("orbita-stream-{}.img", std::process::id()));
        let stale = path.with_extension(format!("{}.0.partial", std::process::id()));
        File::create_new(&stale).unwrap().write_all(b"unrelated").unwrap();
        let mut bytes = vec![9; 4 * CHUNK + 7];
        write_image(&path, bytes.chunks(7007)).unwrap();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        write_image(&path, bytes.chunks(10_001)).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), old);
        *bytes.last_mut().unwrap() = 42;
        write_image(&path, std::iter::once(bytes.as_slice())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read(&stale).unwrap(), b"unrelated");
        fs::remove_file(&path).unwrap();
        fs::remove_file(&stale).unwrap();
    }

    #[test]
    fn keeps_timestamp_and_detects_same_length_changes_in_last_chunk() {
        let path = std::env::temp_dir().join(format!("orbita-output-{}", std::process::id()));
        let mut data = vec![1; CHUNK * 2 + 3];
        File::create_new(&path).unwrap();
        write_if_changed(&path, &data).unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
            .unwrap();
        let before = file.metadata().unwrap().modified().unwrap();
        drop(file);
        write_if_changed(&path, &data).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
        *data.last_mut().unwrap() = 42;
        write_if_changed(&path, &data).unwrap();
        assert_eq!(fs::read(&path).unwrap(), data);
        write_if_changed(&path, &[]).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        fs::remove_file(&path).unwrap();
        assert!(!matches_file(&path, 0, std::iter::empty()).unwrap());
    }

    #[test]
    fn rejects_an_output_directory() {
        assert!(write_if_changed(&std::env::temp_dir(), b"data").is_err());
    }
}
