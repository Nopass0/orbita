//! Exercise the existing write-only exclusive-file contract with ordinary std.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};

fn main() -> io::Result<()> {
    let options = OpenOptions::new().write(true).create_new(true).clone();
    let dir = "/home/проверка std";
    fs::create_dir(dir)?;
    let original = "/home/проверка std/прежнее имя.bin";
    let moved = "/home/проверка std/новое имя.bin";
    let sibling = "/home/проверка std/сосед.txt";
    let bytes = [0, 0x7f, 0x80, 10, 0xff];
    fs::write(sibling, b"preserved\r\n")?;
    assert!(!fs::exists(original)?);
    let mut writer = options.open(original)?;
    assert!(fs::read(original)?.is_empty());
    writer.write_all(&bytes)?;
    assert_eq!(writer.stream_position()?, 5);
    assert_eq!(options.open(original).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(original)?, bytes);
    drop(writer);
    println!("STD_EXCLUSIVE_WRITE_ONLY_PASS");

    let mut live = OpenOptions::new().read(true).write(true).open(original)?;
    live.seek(SeekFrom::Start(4))?;
    fs::rename(original, moved)?;
    let replacement = [0xff, 10, 13, 0x80, 0, 0x7f];
    options.open(original)?.write_all(&replacement)?;
    assert_eq!(options.open(moved).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    live.set_len(3)?;
    assert_eq!(live.stream_position()?, 4);
    live.set_len(7)?;
    assert_eq!(live.stream_position()?, 4);
    let mut zeros = [0xff; 3];
    live.read_exact(&mut zeros)?;
    assert_eq!(zeros, [0; 3]);
    assert_eq!(fs::read(moved)?, [0, 0x7f, 0x80, 0, 0, 0, 0]);
    assert_eq!(fs::read(original)?, replacement);
    assert_eq!(fs::read(sibling)?, b"preserved\r\n");
    println!("STD_EXCLUSIVE_LIVE_RENAME_RESIZE_PASS");
    drop(live);

    let mut slots = Vec::new();
    loop {
        match File::open(original) {
            Ok(file) if slots.len() < 16 => slots.push(file),
            Err(error) if error.kind() == io::ErrorKind::ResourceBusy => break,
            other => panic!("unexpected descriptor allocation: {other:?}"),
        }
    }
    let after_release = "/home/проверка std/после освобождения.bin";
    assert!(!fs::exists(after_release)?);
    assert_eq!(options.open(after_release).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
    assert!(!fs::exists(after_release)?);
    drop(slots.pop().expect("at least one descriptor"));
    options.open(after_release)?.write_all(&bytes)?;
    drop(slots);
    assert_eq!(fs::read(after_release)?, bytes);
    println!("STD_EXCLUSIVE_DESCRIPTOR_RETRY_PASS");
    Ok(())
}
