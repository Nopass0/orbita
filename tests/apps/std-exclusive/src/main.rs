use std::{fs::{self, OpenOptions}, io::{self, Read, Seek, SeekFrom, Write}};

fn main() -> io::Result<()> {
    let path = "/home/create-new-w.bin";
    let payload = [0, 0x80, 13, 10, 0xff];
    OpenOptions::new().write(true).create_new(true).open(path)?.write_all(&payload)?;
    assert_eq!(OpenOptions::new().write(true).create(true).truncate(true)
        .create_new(true).open(path).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(path)?, payload);

    // Combining exclusive creation with append is not covered by this ABI.
    // The PAL must not fall back to the ordinary writable append path.
    const UNSUPPORTED_APPEND: &str = "/home/create-new-append.bin";
    assert!(!fs::exists(UNSUPPORTED_APPEND)?);
    let mut append_only = OpenOptions::new();
    append_only.append(true).create_new(true);
    let mut read_append = OpenOptions::new();
    read_append.read(true).append(true).create_new(true);
    for options in [append_only, read_append] {
        assert_eq!(options.open(UNSUPPORTED_APPEND).unwrap_err().kind(),
            io::ErrorKind::Unsupported);
        assert!(!fs::exists(UNSUPPORTED_APPEND)?);
        assert_eq!(options.open(path).unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(fs::read(path)?, payload);
    }
    println!("ORB_UPSTREAM_STD_CREATE_NEW_APPEND_BOUNDARY_PASS");
    let rw = "/home/create-new-rw.bin";
    let mut file = OpenOptions::new().read(true).write(true).create_new(true).open(rw)?;
    assert_eq!(file.stream_position()?, 0);
    file.write_all(&payload)?;
    file.rewind()?;
    let mut read_back = [0; 5];
    file.read_exact(&mut read_back)?;
    assert_eq!(read_back, payload);
    assert_eq!(OpenOptions::new().write(true).create_new(true).open("/home")
        .unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(OpenOptions::new().write(true).create_new(true).open("/missing/new")
        .unwrap_err().kind(), io::ErrorKind::NotFound);
    assert_eq!(OpenOptions::new().read(true).create_new(true).open("/home/create-new-invalid")
        .unwrap_err().kind(), io::ErrorKind::InvalidInput);
    assert!(!fs::exists("/home/create-new-invalid")?);
    drop(file);
    let mut descriptors = Vec::new();
    loop {
        match fs::File::open(path) {
            Ok(file) if descriptors.len() < 16 => descriptors.push(file),
            Err(error) if error.kind() == io::ErrorKind::ResourceBusy => break,
            other => panic!("unexpected descriptor allocation: {other:?}"),
        }
    }
    assert!(!descriptors.is_empty());
    const AFTER_RELEASE: &str = "/home/create-new-slot.bin";
    let options = OpenOptions::new().write(true).create_new(true).clone();
    assert!(!fs::exists(AFTER_RELEASE)?);
    assert_eq!(options.open(AFTER_RELEASE).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
    assert!(!fs::exists(AFTER_RELEASE)?);
    let mut existing = [0; 5];
    descriptors.last_mut().unwrap().read_exact(&mut existing)?;
    assert_eq!(existing, payload);
    drop(descriptors.pop());
    options.open(AFTER_RELEASE)?.write_all(&payload)?;
    assert_eq!(fs::read(AFTER_RELEASE)?, payload);
    drop(descriptors);

    const NESTED: &str = "/home/проверка std/новый файл.bin";
    const SIBLING: &str = "/home/проверка std/сосед.txt";
    // Autorun runs before the persistent volume is imported; the ordinary
    // app lays out its own directory in the current guest filesystem.
    fs::create_dir("/home/проверка std")?;
    fs::write(SIBLING, b"preserved\r\n")?;
    assert!(!fs::exists(NESTED)?);
    let mut created = fs::File::create_new(NESTED)?;
    assert!(fs::read(NESTED)?.is_empty());
    created.write_all(&payload)?;
    drop(created);
    assert_eq!(fs::File::create_new(NESTED).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(NESTED)?, payload);
    assert_eq!(fs::read(SIBLING)?, b"preserved\r\n");
    const OLD: &str = "/home/проверка std/прежнее имя.bin";
    const MOVED: &str = "/home/проверка std/новое имя.bin";
    fs::File::create_new(OLD)?.write_all(&payload)?;
    let mut live = OpenOptions::new().read(true).write(true).open(OLD)?;
    let mut prefix = [0; 2];
    live.read_exact(&mut prefix)?;
    assert_eq!(prefix, payload[..2]);
    fs::rename(OLD, MOVED)?;
    assert!(!fs::exists(OLD)?);
    assert_eq!(fs::File::create_new(MOVED).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(MOVED)?, payload);
    let replacement = [0xff, 10, 13, 0x80, 0, 0x7f];
    fs::File::create_new(OLD)?.write_all(&replacement)?;
    assert_eq!(fs::read(OLD)?, replacement);
    assert_eq!(fs::read(MOVED)?, payload);
    assert_eq!(fs::metadata(OLD)?.len(), replacement.len() as u64);
    assert_eq!(live.metadata()?.len(), payload.len() as u64);
    assert_eq!(live.stream_position()?, 2);
    let mut tail = Vec::new();
    live.read_to_end(&mut tail)?;
    assert_eq!(tail, payload[2..]);
    live.rewind()?;
    let mut whole = [0; 5];
    live.read_exact(&mut whole)?;
    assert_eq!(whole, payload);
    println!("ORB_UPSTREAM_STD_CREATE_NEW_LIVE_RENAME_PASS");
    // Write through the old handle after recreating its former pathname.
    // The new name denotes the original inode; the old path remains a
    // separate file. Neither length nor bytes outside this range change.
    assert_eq!(live.seek(SeekFrom::Start(1))?, 1);
    live.write_all(&[0x7e, 0x81])?;
    assert_eq!(live.stream_position()?, 3);
    let edited = [0, 0x7e, 0x81, 10, 0xff];
    assert_eq!(live.metadata()?.len(), edited.len() as u64);
    live.rewind()?;
    live.read_exact(&mut whole)?;
    assert_eq!(whole, edited);
    assert_eq!(fs::read(MOVED)?, edited);
    assert_eq!(fs::read(OLD)?, replacement);
    println!("ORB_UPSTREAM_STD_CREATE_NEW_LIVE_RENAME_WRITE_PASS");

    // Resizing that same live descriptor must not retarget the recreated path,
    // change this cursor, or expose discarded bytes after zero extension.
    assert_eq!(live.seek(SeekFrom::Start(4))?, 4);
    live.set_len(3)?;
    assert_eq!(live.stream_position()?, 4);
    assert_eq!(live.metadata()?.len(), 3);
    assert_eq!(fs::read(MOVED)?, edited[..3]);
    assert_eq!(fs::read(OLD)?, replacement);
    live.set_len(7)?;
    assert_eq!(live.stream_position()?, 4);
    assert_eq!(live.metadata()?.len(), 7);
    let mut zeros = [0xff; 3];
    live.read_exact(&mut zeros)?;
    assert_eq!(zeros, [0; 3]);
    assert_eq!(fs::read(MOVED)?, [0, 0x7e, 0x81, 0, 0, 0, 0]);
    assert_eq!(fs::read(OLD)?, replacement);
    println!("ORB_UPSTREAM_STD_CREATE_NEW_LIVE_RENAME_RESIZE_PASS");

    // A read-only descriptor must neither resize the file nor move either
    // cursor. After shrink-to-zero, the old writable cursor is still at 7.
    let mut observer = fs::File::open(MOVED)?;
    observer.seek(SeekFrom::Start(2))?;
    for len in [0, 9] {
        assert_eq!(observer.set_len(len).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(observer.stream_position()?, 2);
        assert_eq!(live.stream_position()?, 7);
        assert_eq!(fs::read(MOVED)?, [0, 0x7e, 0x81, 0, 0, 0, 0]);
        assert_eq!(fs::read(OLD)?, replacement);
    }
    println!("ORB_UPSTREAM_STD_SET_LEN_READ_ONLY_PASS");

    live.set_len(0)?;
    assert_eq!(live.stream_position()?, 7);
    assert_eq!(observer.stream_position()?, 2);
    assert!(fs::read(MOVED)?.is_empty());
    // An Orbita write cannot fill the gap itself. Explicitly extend first.
    assert_eq!(live.write(&[0xa5, 0x5a]).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    assert_eq!(live.stream_position()?, 7);
    assert!(fs::read(MOVED)?.is_empty());
    live.set_len(7)?;
    assert_eq!(live.stream_position()?, 7);
    live.write_all(&[0xa5, 0x5a])?;
    assert_eq!(live.stream_position()?, 9);
    assert_eq!(fs::read(MOVED)?, [0, 0, 0, 0, 0, 0, 0, 0xa5, 0x5a]);
    assert_eq!(fs::read(OLD)?, replacement);
    println!("ORB_UPSTREAM_STD_SET_LEN_EXPLICIT_EXTEND_PASS");


    assert_eq!(fs::read(SIBLING)?, b"preserved\r\n");
    println!("ORB_UPSTREAM_STD_CREATE_NEW_RENAME_PASS");
    println!("ORB_UPSTREAM_STD_CREATE_NEW_UTF8_PASS");
    println!("ORB_UPSTREAM_STD_CREATE_NEW_SLOT_PASS");
    println!("ORB_UPSTREAM_STD_CREATE_NEW_PASS");
    Ok(())
}
