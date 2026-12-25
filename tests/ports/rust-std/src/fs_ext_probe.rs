//! Exercise file resizing, flushing and symbolic links through upstream std.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

unsafe extern "C" {
    fn orb_std_symlink(target: *const u8, target_len: usize,
                       link: *const u8, link_len: usize) -> i64;
}

pub fn verify() -> io::Result<()> {
    const PATH: &str = "/home/upstream-std-set-len.bin";
    const LINK: &str = "/home/upstream-std-link";
    fs::write(PATH, b"abcdef")?;
    let file = OpenOptions::new().write(true).open(PATH)?;
    file.set_len(3)?;
    assert_eq!(fs::read(PATH)?, b"abc");
    file.set_len(6)?;
    assert_eq!(fs::read(PATH)?, b"abc\0\0\0");
    file.sync_all()?;
    file.sync_data()?;
    let descriptor_metadata = file.metadata()?;
    assert_eq!(descriptor_metadata.len(), 6);
    let mut read_only_permissions = descriptor_metadata.permissions();
    read_only_permissions.set_readonly(true);
    file.set_permissions(read_only_permissions)?;
    assert!(fs::metadata(PATH)?.permissions().readonly());
    let read_only = File::open(PATH)?;
    assert!(read_only.set_len(1).is_err());

    const RW_PATH: &str = "/home/upstream-std-rw.bin";
    fs::write(RW_PATH, b"abcd")?;
    let mut read_write = OpenOptions::new().read(true).write(true).open(RW_PATH)?;
    read_write.seek(SeekFrom::Start(1))?;
    read_write.write_all(b"Z")?;
    read_write.seek(SeekFrom::Start(0))?;
    let mut rw_bytes = [0u8; 4];
    read_write.read_exact(&mut rw_bytes)?;
    assert_eq!(&rw_bytes, b"aZcd");
    fs::remove_file(RW_PATH)?;

    let code = unsafe {
        orb_std_symlink(PATH.as_ptr(), PATH.len(), LINK.as_ptr(), LINK.len())
    };
    assert_eq!(code, 0);
    assert_eq!(fs::read_link(LINK)?, PathBuf::from(PATH));
    assert_eq!(fs::read(LINK)?, b"abc\0\0\0");
    fs::write(LINK, b"through-link")?;
    assert_eq!(fs::read(PATH)?, b"through-link");
    fs::remove_file(LINK)?;
    assert!(!fs::exists(LINK)?);
    assert!(fs::exists(PATH)?);
    println!("upstream std: set_len, sync_all and symlink read/follow passed");
    Ok(())
}
