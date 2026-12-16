//! An ordinary Cargo binary shared by host and native Orbita checks.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const SEEK_DATA: &[u8] = b"012\x00\xff56\r\n9xy";
const LINES_DATA: &[u8] = b"ok \xf0\x9f\x99\x82\r\nbad \xff token\ngood\n";
const SPLIT_DATA: &[u8] = b";A\0\xff;\r\n;;tail";

fn seed(path: &Path, data: &[u8]) -> io::Result<()> {
    assert_eq!(File::open(path).unwrap_err().kind(), io::ErrorKind::NotFound);
    fs::write(path, data)?;
    assert_eq!(fs::read(path)?, data);
    Ok(())
}

fn binary_seek(path: &Path) -> io::Result<()> {
    seed(path, SEEK_DATA)?;
    let mut stream = BufReader::with_capacity(4, File::open(path)?);
    assert_eq!(stream.fill_buf()?, b"012\0");
    assert_eq!(stream.fill_buf()?, b"012\0");
    stream.consume(2);
    assert_eq!(stream.stream_position()?, 2);
    stream.seek_relative(1)?;
    assert_eq!(stream.stream_position()?, 3);
    let mut crossing = [0; 2];
    stream.read_exact(&mut crossing)?;
    assert_eq!(crossing, [0, 0xff]);
    assert_eq!(stream.stream_position()?, 5);
    stream.seek_relative(-4)?;
    assert_eq!(stream.stream_position()?, 1);
    let mut byte = [0];
    stream.read_exact(&mut byte)?;
    assert_eq!(byte, [b'1']);
    assert_eq!(stream.seek(SeekFrom::End(-2))?, 10);
    let mut tail = [0; 2];
    stream.read_exact(&mut tail)?;
    assert_eq!(tail, *b"xy");
    assert_eq!(stream.stream_position()?, SEEK_DATA.len() as u64);
    assert!(stream.fill_buf()?.is_empty());
    assert_eq!(stream.read(&mut byte)?, 0);
    assert_eq!(fs::read(path)?, SEEK_DATA);
    Ok(())
}

fn invalid_utf8_line(path: &Path) -> io::Result<()> {
    seed(path, LINES_DATA)?;
    let mut source = File::open(path)?;
    let mut direct = String::from("prefix:");
    assert_eq!(source.read_to_string(&mut direct).unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert_eq!(direct, "prefix:");
    let mut stream = BufReader::with_capacity(3, File::open(path)?);
    let mut text = String::new();
    assert_eq!(stream.read_line(&mut text)?, "ok 🙂\r\n".len());
    assert_eq!(text, "ok 🙂\r\n");
    assert_eq!(stream.read_line(&mut text).unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert_eq!(text, "ok 🙂\r\n");
    assert_eq!(stream.read_line(&mut text)?, b"good\n".len());
    assert_eq!(text, "ok 🙂\r\ngood\n");
    assert_eq!(stream.read_line(&mut text)?, 0);
    assert_eq!(stream.read_line(&mut text)?, 0);
    assert_eq!(fs::read(path)?, LINES_DATA);
    Ok(())
}

fn binary_delimiters(path: &Path) -> io::Result<()> {
    seed(path, SPLIT_DATA)?;
    let mut stream = BufReader::with_capacity(2, File::open(path)?);
    let mut accumulated = vec![0x7f];
    for record in [&b";"[..], b"A\0\xff;", b"\r\n;", b";", b"tail", b"", b""] {
        let previous = accumulated.clone();
        assert_eq!(stream.read_until(b';', &mut accumulated)?, record.len());
        assert_eq!(&accumulated[..previous.len()], &previous);
        assert_eq!(&accumulated[previous.len()..], record);
    }
    let stream = BufReader::with_capacity(3, File::open(path)?);
    let tokens = stream.split(b';').collect::<io::Result<Vec<_>>>()?;
    assert_eq!(tokens, [b"".to_vec(), b"A\0\xff".to_vec(), b"\r\n".to_vec(), b"".to_vec(), b"tail".to_vec()]);
    assert_eq!(fs::read(path)?, SPLIT_DATA);
    Ok(())
}

fn main() -> io::Result<()> {
    let arg = std::env::args_os().nth(1);
    let dir = arg.as_deref().map(Path::new).unwrap_or(Path::new("/home"));
    binary_seek(&dir.join("std-buffered-seek.bin"))?;
    println!("ORB_STD_BUFFERED_FILE_SEEK_OK");
    invalid_utf8_line(&dir.join("std-buffered-lines.bin"))?;
    println!("ORB_STD_BUFFERED_FILE_LINES_OK");
    binary_delimiters(&dir.join("std-buffered-split.bin"))?;
    println!("ORB_STD_BUFFERED_FILE_SPLIT_OK");
    Ok(())
}
