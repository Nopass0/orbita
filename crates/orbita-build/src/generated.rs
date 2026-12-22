//! Stable timestamps let Cargo reuse kernels that embed an unchanged package image.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

const CHUNK: usize = 64 * 1024;

fn matches_file(path: &Path, data: &[u8]) -> io::Result<bool> {
    let mut input = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    if input.metadata()?.len() != data.len() as u64 {
        return Ok(false);
    }
    // A fixture can exceed 100 MiB. Never allocate a second copy to compare it.
    let mut block = [0; CHUNK];
    for expected in data.chunks(CHUNK) {
        input.read_exact(&mut block[..expected.len()])?;
        if &block[..expected.len()] != expected {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Keep the previous file and its modification time when bytes already match.
pub(crate) fn write_if_changed(path: &Path, data: &[u8]) -> io::Result<()> {
    if !matches_file(path, data)? {
        fs::write(path, data)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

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
        assert!(!matches_file(&path, &[]).unwrap());
    }

    #[test]
    fn rejects_an_output_directory() {
        assert!(write_if_changed(&std::env::temp_dir(), b"data").is_err());
    }
}
