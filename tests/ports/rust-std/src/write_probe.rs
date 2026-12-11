use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, IoSlice, Read, Seek, SeekFrom, Write};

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
    verify_append()?;
    verify_buffered_append()?;
    assert_eq!(OpenOptions::new().append(true).create(true).open(PATH).unwrap_err().kind(),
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
    assert_eq!(OpenOptions::new().append(true).open(PATH).unwrap_err().kind(),
        io::ErrorKind::ResourceBusy);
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

/// Verify existing-file append with two live handles and the usual write limits.
fn verify_append() -> io::Result<()> {
    const PATH: &str = "/home/upstream-std-append.bin";
    assert_eq!(OpenOptions::new().append(true).open(PATH).unwrap_err().kind(),
        io::ErrorKind::NotFound);
    assert!(!fs::exists(PATH)?);
    fs::write(PATH, b"head")?;
    let mut a = OpenOptions::new().append(true).open(PATH)?;
    let mut b = OpenOptions::new().write(true).append(true).open(PATH)?;
    assert_eq!(a.write(&[])?, 0);
    a.write_all(b"A\0")?;
    b.write_all(&[255, b'B'])?;
    a.write_all(b"C")?;
    assert_eq!(fs::read(PATH)?, b"headA\0\xffBC");
    assert!(a.read(&mut [0]).is_err());
    assert!(b.seek(SeekFrom::Start(0)).is_err());
    assert!(a.sync_all().is_err());
    assert!(OpenOptions::new().append(true).open("/home").is_err());
    for options in [
        OpenOptions::new().append(true).create(true).clone(),
        OpenOptions::new().append(true).read(true).clone(),
        OpenOptions::new().append(true).truncate(true).clone(),
        OpenOptions::new().append(true).create_new(true).clone(),
    ] {
        assert_eq!(options.open(PATH).unwrap_err().kind(), io::ErrorKind::Unsupported);
    }
    assert_eq!(fs::read(PATH)?, b"headA\0\xffBC");
    println!("upstream std: existing-file append follows EOF across handles");
    Ok(())
}

/// A user-space flush makes buffered bytes visible through another handle.
/// It does not turn unsupported device sync operations into durability.
fn verify_buffered_append() -> io::Result<()> {
    const PATH: &str = "/home/upstream-std-buffered-append.bin";
    assert!(!fs::exists(PATH)?);
    fs::write(PATH, b"head")?;

    let mut buffered = BufWriter::with_capacity(8, OpenOptions::new().append(true).open(PATH)?);
    let mut other = OpenOptions::new().append(true).open(PATH)?;
    buffered.write_all(b"A\0")?;
    assert_eq!(buffered.buffer(), b"A\0");
    assert_eq!(fs::read(PATH)?, b"head");
    other.write_all(b"B")?;
    buffered.flush()?;
    assert!(buffered.buffer().is_empty());
    assert_eq!(fs::read(PATH)?, b"headBA\0");

    buffered.write_all(&[0xff, b'C'])?;
    // into_inner must report a flush error, unlike relying on Drop alone.
    let file = buffered.into_inner().map_err(|error| error.into_error())?;
    assert_eq!(fs::read(PATH)?, b"headBA\0\xffC");
    assert!(file.sync_all().is_err());
    println!("upstream std: BufWriter flush and into_inner preserve append bytes");
    Ok(())
}
