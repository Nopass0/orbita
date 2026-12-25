use std::fs::{self, OpenOptions};
use std::io::{self, Seek, Write};

/// Plain write-only open preserves the tail; explicit append still adds bytes.
pub fn verify(path: &str) -> io::Result<()> {
    let open = OpenOptions::new().write(true).clone();
    assert_eq!(open.open(path).unwrap_err().kind(), io::ErrorKind::NotFound);
    fs::write(path, b"01234567")?;

    let mut writer = open.open(path)?;
    assert_eq!(writer.stream_position()?, 0);
    assert_eq!(fs::read(path)?, b"01234567");
    writer.write_all(b"WR")?;
    assert_eq!(writer.stream_position()?, 2);
    drop(writer);
    assert_eq!(fs::read(path)?, b"WR234567");

    let mut append = OpenOptions::new().append(true).open(path)?;
    append.write_all(b"!")?;
    assert_eq!(append.stream_position()?, 9);
    drop(append);
    assert_eq!(fs::read(path)?, b"WR234567!");
    fs::remove_file(path)?;
    assert_eq!(fs::metadata(path).unwrap_err().kind(), io::ErrorKind::NotFound);

    println!("upstream std: write-only open preserves the tail and differs from append");
    Ok(())
}
