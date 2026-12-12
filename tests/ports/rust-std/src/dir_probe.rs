//! Guest verification of directory listing, metadata and removal through the
//! existing filesystem ABI (no new kernel entries).
use std::fs;
use std::io;
use std::path::Path;

/// Verify listings, entry types, path metadata, whole-file copy and removal.
pub(crate) fn verify() -> io::Result<()> {
    let first = "/home/dir-probe-a.bin";
    let second = "/home/dir-probe-b.bin";
    let copied = "/home/dir-probe-copy.bin";
    fs::write(first, b"alpha")?;
    fs::write(second, b"beta")?;

    let names: Vec<String> = fs::read_dir("/home")?
        .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_, _>>()?;
    assert!(names.iter().any(|name| name == "dir-probe-a.bin"));
    assert!(names.iter().any(|name| name == "dir-probe-b.bin"));
    assert!(!names.iter().any(|name| name == "." || name == ".."));

    let root_entries = fs::read_dir("/")?;
    let mut saw_home = false;
    for entry in root_entries {
        let entry = entry?;
        if entry.file_name() == "home" {
            saw_home = true;
            assert!(entry.file_type()?.is_dir());
            assert!(!entry.file_type()?.is_file());
        }
    }
    assert!(saw_home);

    let entry = fs::read_dir("/home")?
        .find_map(|entry| {
            let entry = entry.ok()?;
            (entry.file_name() == "dir-probe-a.bin").then_some(entry)
        })
        .expect("created file is listed");
    assert!(entry.file_type()?.is_file());
    let metadata = entry.metadata()?;
    assert!(metadata.is_file());
    assert!(!metadata.is_dir());
    assert_eq!(metadata.len(), 5);
    assert!(fs::metadata("/home")?.is_dir());
    assert_eq!(fs::metadata("/home")?.len(), 0);
    assert_eq!(fs::metadata("/missing-std-fixture").unwrap_err().kind(), io::ErrorKind::NotFound);
    let open = fs::File::open(second)?;
    assert_eq!(open.metadata()?.len(), 4);
    assert_eq!(Path::new("/home").canonicalize()?, Path::new("/home"));

    assert_eq!(fs::copy(first, copied)?, 5);
    assert_eq!(fs::read(copied)?, b"alpha".as_slice());
    assert_eq!(fs::metadata(copied)?.len(), 5);
    fs::remove_file(first)?;
    assert!(!fs::exists(first)?);
    assert_eq!(fs::remove_file(first).unwrap_err().kind(), io::ErrorKind::NotFound);
    assert_eq!(fs::remove_file("/home").unwrap_err().kind(), io::ErrorKind::IsADirectory);
    assert!(fs::remove_dir("/home").is_err());
    assert_eq!(fs::read_dir("/missing-std-fixture").unwrap_err().kind(), io::ErrorKind::NotFound);
    assert!(fs::read_dir(copied).is_err());
    assert!(Path::new("/missing-std-fixture").canonicalize().is_err());

    let tree = "/home/dir-probe-tree";
    fs::create_dir(tree)?;
    assert!(fs::metadata(tree)?.is_dir());
    assert_eq!(fs::create_dir(tree).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    fs::write("/home/dir-probe-tree/child.txt", b"nested")?;
    assert_eq!(fs::read_dir(tree)?.count(), 1);
    fs::rename("/home/dir-probe-tree/child.txt", "/home/dir-probe-renamed.txt")?;
    assert!(!fs::exists("/home/dir-probe-tree/child.txt")?);
    assert_eq!(fs::read("/home/dir-probe-renamed.txt")?, b"nested".as_slice());
    fs::remove_dir(tree)?;
    assert!(!fs::exists(tree)?);
    assert!(fs::remove_dir(tree).is_err());
    fs::remove_file("/home/dir-probe-renamed.txt")?;

    fs::remove_file(second)?;
    fs::remove_file(copied)?;

    let permission_path = "/home/dir-probe-perm.txt";
    fs::write(permission_path, b"x")?;
    let permissions = fs::metadata(permission_path)?.permissions();
    assert!(!permissions.readonly());
    let mut readonly = permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(permission_path, readonly)?;
    assert!(fs::metadata(permission_path)?.permissions().readonly());
    let handle = fs::File::open(permission_path)?;
    handle.set_permissions(permissions)?;
    assert!(!fs::metadata(permission_path)?.permissions().readonly());
    fs::remove_file(permission_path)?;
    println!("upstream std: directory listing, metadata, copy and removal passed");

    let lock_path = "/home/dir-probe-lock.txt";
    fs::write(lock_path, b"x")?;
    let first = fs::File::open(lock_path)?;
    let second = fs::File::open(lock_path)?;
    first.lock()?;
    assert!(second.try_lock().is_err());
    first.unlock()?;
    second.try_lock()?;
    second.unlock()?;
    first.lock_shared()?;
    second.lock_shared()?;
    assert!(first.try_lock().is_err());
    first.unlock()?;
    second.unlock()?;
    fs::remove_file(lock_path)?;
    println!("upstream std: advisory file locks passed");
    Ok(())
}
