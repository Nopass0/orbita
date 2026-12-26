//! Guest verification of the existing whole-file operation; not a writable File.
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};

/// Verify exact bytes, rejected paths, and offsets on an already-open reader.
pub(crate) fn verify() -> io::Result<()> {
    const PATH: &str = "/home/upstream-std-replace.bin";
    fs::write(PATH, b"before")?;
    let mut reader = File::open(PATH)?;
    assert_eq!(reader.seek(SeekFrom::Start(2))?, 2);

    let err = fs::write("/missing-std-fixture/child", b"no").unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    assert_eq!(fs::write("/home", b"no").unwrap_err().kind(), io::ErrorKind::InvalidInput);
    assert_eq!(fs::write("/home/upstream-std\0invalid", b"no").unwrap_err().kind(), io::ErrorKind::InvalidInput);
    assert_eq!(fs::read(PATH)?, b"before".as_slice());
    assert_eq!(reader.stream_position()?, 2);

    fs::write(PATH, [0x61, 0, 0xff])?;
    let mut tail = [0; 1];
    reader.read_exact(&mut tail)?;
    assert_eq!(tail, [0xff]);
    assert_eq!(reader.read(&mut tail)?, 0);
    assert_eq!(fs::read(PATH)?, [0x61, 0, 0xff]);

    fs::write(PATH, [])?;
    assert!(fs::exists(PATH)?);
    assert_eq!(reader.seek(SeekFrom::End(0))?, 0);
    assert_eq!(reader.read(&mut tail)?, 0);
    assert!(fs::read(PATH)?.is_empty());
    println!("upstream std: whole-file replace, empty write and path errors passed");
    Ok(())
}
