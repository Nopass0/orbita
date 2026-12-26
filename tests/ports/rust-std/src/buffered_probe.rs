//! Exercise native read-ahead, logical cursor accounting and text records.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};

/// Check exact data, both seek paths and repeated EOF on a native file.
pub(super) fn verify() -> io::Result<()> {
    const PATH: &str = "/home/upstream-std-buffered.txt";
    const DATA: &str = "alpha\r\nпривет\nlast";
    fs::write(PATH, DATA.as_bytes())?;
    let mut reader = BufReader::with_capacity(7, File::open(PATH)?);

    assert_eq!(reader.fill_buf()?, b"alpha\r\n");
    reader.consume(3);
    assert_eq!(reader.stream_position()?, 3);
    reader.seek_relative(2)?;
    assert_eq!(reader.stream_position()?, 5);
    assert_eq!(reader.fill_buf()?, b"\r\n");

    let mut line = String::new();
    assert_eq!(reader.read_line(&mut line)?, 2);
    assert_eq!(line, "\r\n");
    line.clear();
    assert_eq!(reader.read_line(&mut line)?, "привет\n".len());
    assert_eq!(line, "привет\n");
    let next_line = ("alpha\r\nпривет\n".len()) as u64;
    assert_eq!(reader.stream_position()?, next_line);

    // Leave the read-ahead window: Current is relative to the logical cursor,
    // not the underlying descriptor position at the end of buffered bytes.
    reader.seek_relative(-12)?;
    assert_eq!(reader.stream_position()?, next_line - 12);
    let mut middle = [0; 3];
    reader.read_exact(&mut middle)?;
    assert_eq!(middle, DATA.as_bytes()[8..11]);

    assert_eq!(reader.seek(SeekFrom::End(-4))?, next_line);
    line.clear();
    assert_eq!(reader.read_line(&mut line)?, 4);
    assert_eq!(line, "last");
    assert_eq!(reader.read_line(&mut line)?, 0);
    assert!(reader.fill_buf()?.is_empty());
    assert_eq!(line, "last");

    reader.rewind()?;
    let mut lines = reader.lines();
    for expected in ["alpha", "привет", "last"] {
        assert_eq!(lines.next().expect("expected one record")?, expected);
    }
    assert!(lines.next().is_none());
    println!("upstream std: BufReader logical seek, CRLF, split UTF-8 and EOF passed");
    Ok(())
}
