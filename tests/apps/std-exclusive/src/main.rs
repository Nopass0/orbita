use std::{fs::{self, OpenOptions}, io::{self, Read, Seek, Write}};

fn main() -> io::Result<()> {
    let path = "/home/create-new-w.bin";
    let payload = [0, 0x80, 13, 10, 0xff];
    OpenOptions::new().write(true).create_new(true).open(path)?.write_all(&payload)?;
    assert_eq!(OpenOptions::new().write(true).create(true).truncate(true)
        .create_new(true).open(path).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(path)?, payload);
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
    println!("ORB_UPSTREAM_STD_CREATE_NEW_PASS");
    Ok(())
}
