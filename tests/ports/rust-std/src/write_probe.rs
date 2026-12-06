use std::fs::{self, File, OpenOptions};
use std::io::{self, IoSlice, Read, Seek, SeekFrom, Write};

/// Checks the ordinary std interface against the live ring-3 filesystem.
pub fn verify() -> io::Result<()> {
    const PATH: &str = "/home/upstream-std-sequential.bin";
    const OLD: &[u8] = b"old contents";
    assert!(!fs::exists(PATH)?);
    let mut writer = File::create(PATH)?;
    assert_eq!(writer.write(&[])?, 0);
    writer.write_all(b"a\0")?;
    assert_eq!(writer.write_vectored(&[IoSlice::new(&[]), IoSlice::new(&[255, b'b'])])?, 2);
    writer.flush()?;
    assert!(writer.seek(SeekFrom::Start(0)).is_err());
    assert!(writer.read(&mut [0]).is_err());
    assert!(writer.try_clone().is_err());
    writer.write_all(b"!")?;
    drop(writer);
    assert_eq!(fs::read(PATH)?, b"a\0\xffb!");

    fs::write(PATH, OLD)?;
    let mut reader = File::open(PATH)?;
    assert!(reader.write(b"not written").is_err());
    assert_eq!(reader.stream_position()?, 0);
    assert_eq!(fs::read(PATH)?, OLD);
    assert_eq!(OpenOptions::new().append(true).open(PATH).unwrap_err().kind(),
        io::ErrorKind::Unsupported);
    let mut writer = File::create(PATH)?;
    assert_eq!(reader.read(&mut [0])?, 0);
    writer.write_all(b"short")?;
    drop(writer);
    drop(reader);
    assert_eq!(fs::read(PATH)?, b"short");
    assert_eq!(File::create("/never-created-parent/file").unwrap_err().kind(),
        io::ErrorKind::NotFound);
    assert!(File::create("/home").is_err());
    assert!(File::create("/home/bad\0path").is_err());

    let mut slots = Vec::new();
    loop {
        match File::open(PATH) {
            Ok(file) if slots.len() < 16 => slots.push(file),
            Err(error) if error.kind() == io::ErrorKind::ResourceBusy => break,
            _ => panic!("descriptor limit was not enforced"),
        }
    }
    assert!(!slots.is_empty());
    assert_eq!(File::create(PATH).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
    let mut intact = [0; 5];
    slots.last_mut().unwrap().read_exact(&mut intact)?;
    assert_eq!(&intact, b"short");
    slots.pop();
    drop(File::create(PATH)?);
    assert_eq!(fs::read(PATH)?, b"");
    assert!(File::open(PATH).is_ok());
    println!("upstream std: writable File, access checks and descriptor limit passed");
    Ok(())
}
