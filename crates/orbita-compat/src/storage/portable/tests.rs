use super::*;
use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

const LINUX: &[u8] = include_bytes!("../../../tests/examples/hello.elf");
const WINDOWS: &[u8] = include_bytes!("../../../tests/examples/hello.exe");
const SOURCE: &str = "/home/user/hello.exe";
const COPY: &str = "/home/user/Portable/hello.exe";

fn volume() -> MemoryVolume {
    let block = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        4096,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.create_dir_all("/home/user").unwrap();
    fs.replace_file_path(SOURCE, WINDOWS).unwrap();
    fs
}

fn change(fs: &MemoryVolume, path: &str) -> Arc<Portable> {
    review(fs, path).unwrap().portable.unwrap()
}

#[test]
fn two_native_copies_have_independent_paths_and_no_implicit_execution() {
    let mut fs = volume();
    fs.replace_file_path("/home/user/hello", LINUX).unwrap();
    let linux = change(&fs, "/home/user/hello");
    let windows = change(&fs, SOURCE);
    assert!(!linux.removing() && !windows.removing());
    assert_eq!(linux.target(), "/home/user/Portable/hello.elf");
    assert_eq!(windows.target(), COPY);
    assert_eq!(fs.stat_path_nofollow(DIRECTORY), Err(FsError::NotFound));
    apply(&mut fs, &windows).unwrap();
    apply(&mut fs, &linux).unwrap();
    assert_eq!(catalog(&fs).unwrap(), ["hello.elf", "hello.exe"]);
    assert!(Arc::ptr_eq(
        &fs.file_version(SOURCE).unwrap(),
        &fs.file_version(COPY).unwrap()
    ));
    fs.replace_file_path(SOURCE, b"replacement").unwrap();
    fs.remove_path("/home/user/hello").unwrap();
    let pe = review(&fs, COPY).unwrap();
    let elf = review(&fs, linux.target()).unwrap();
    assert_eq!(pe.task.run().unwrap().stdout, "Hello from Windows\r\n");
    assert_eq!(elf.task.run().unwrap().stdout, "Hello from Linux\n");
    let remove = pe.portable.unwrap();
    assert!(remove.removing());
    apply(&mut fs, &remove).unwrap();
    assert_eq!(apply(&mut fs, &remove), Err(Error::Changed));
    assert_eq!(fs.read_file_path(SOURCE).unwrap(), b"replacement");
    assert_eq!(catalog(&fs).unwrap(), ["hello.elf"]);
}

#[test]
fn duplicate_names_and_unknown_destinations_never_replace_data() {
    let mut fs = volume();
    let create = change(&fs, SOURCE);
    fs.create_dir_all(DIRECTORY).unwrap();
    for name in [COPY, "/home/user/Portable/HELLO.EXE"] {
        fs.replace_file_path(name, b"reserved").unwrap();
        assert_eq!(apply(&mut fs, &create), Err(Error::Installed));
        assert_eq!(fs.read_file_path(name).unwrap(), b"reserved");
        assert!(catalog(&fs).unwrap().is_empty());
        fs.remove_path(name).unwrap();
    }
    fs.create_symlink_path(COPY, "/home/user/missing").unwrap();
    assert_eq!(apply(&mut fs, &create), Err(Error::Installed));
    assert_eq!(fs.read_link_path(COPY).unwrap(), "/home/user/missing");
    fs.remove_path(COPY).unwrap();
    fs.create_dir_all(COPY).unwrap();
    assert_eq!(apply(&mut fs, &create), Err(Error::Installed));
    assert!(fs.stat_path_nofollow(COPY).unwrap().is_directory());
}

#[test]
fn both_actions_check_session_volume_and_even_identical_replacements() {
    let mut fs = volume();
    let other = change(&volume(), SOURCE);
    assert_eq!(apply(&mut fs, &other), Err(Error::Changed));
    let create = change(&fs, SOURCE);
    fs.replace_file_path(SOURCE, WINDOWS).unwrap();
    assert_eq!(apply(&mut fs, &create), Err(Error::Changed));
    let create = change(&fs, SOURCE);
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert_eq!(apply(&mut fs, &create), Err(Error::Changed));
    let create = change(&fs, SOURCE);
    apply(&mut fs, &create).unwrap();
    let remove = change(&fs, COPY);
    fs.replace_file_path(COPY, WINDOWS).unwrap();
    assert_eq!(apply(&mut fs, &remove), Err(Error::Changed));
    let remove = change(&fs, COPY);
    fs.select_desktop_home(1001, [1; 16], false).unwrap();
    assert!(catalog(&fs).unwrap().is_empty());
    assert_eq!(apply(&mut fs, &remove), Err(Error::Changed));
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert_eq!(apply(&mut fs, &remove), Err(Error::Changed));
    assert_eq!(fs.read_file_path(COPY).unwrap(), WINDOWS);
}

#[test]
fn aliases_and_misleading_names_are_not_installable() {
    let mut fs = volume();
    for name in [
        "hello.elf",
        "LPT2.exe",
        ".hello.exe",
        "hello.exe ",
        "hello.exe.txt",
    ] {
        let path = format!("/home/user/{name}");
        fs.replace_file_path(&path, WINDOWS).unwrap();
        assert!(review(&fs, &path).unwrap().portable.is_none());
    }
    fs.replace_file_path("/home/user/bad.exe", b"MZ").unwrap();
    assert!(review(&fs, "/home/user/bad.exe").is_err());
    let create = change(&fs, SOURCE);
    fs.create_dir_all("/home/user/other").unwrap();
    fs.create_symlink_path(DIRECTORY, "/home/user/other")
        .unwrap();
    assert_eq!(apply(&mut fs, &create), Err(Error::Storage));
    assert_eq!(catalog(&fs), Err(Error::Storage));
    assert_eq!(
        fs.stat_path_nofollow("/home/user/other/hello.exe"),
        Err(FsError::NotFound)
    );
    fs.remove_path(DIRECTORY).unwrap();
    fs.create_hard_link_path(SOURCE, "/home/user/other/link")
        .unwrap();
    assert!(review(&fs, SOURCE).unwrap().portable.is_none());
    assert_eq!(apply(&mut fs, &create), Err(Error::Changed));
    fs.remove_path("/home/user/other/link").unwrap();
    let create = change(&fs, SOURCE);
    apply(&mut fs, &create).unwrap();
    let remove = change(&fs, COPY);
    fs.remove_path(COPY).unwrap();
    fs.create_symlink_path(COPY, SOURCE).unwrap();
    assert_eq!(apply(&mut fs, &remove), Err(Error::Changed));
    assert_eq!(fs.read_file_path(SOURCE).unwrap(), WINDOWS);
}

#[test]
fn installation_budget_counts_files_and_bytes_before_writing() {
    let mut fs = volume();
    fs.create_dir_all(DIRECTORY).unwrap();
    let create = change(&fs, SOURCE);
    for i in 0..MAX_INSTALLED {
        fs.replace_file_path(&format!("{DIRECTORY}/t{i}.exe"), WINDOWS)
            .unwrap();
    }
    assert_eq!(catalog(&fs).unwrap().len(), MAX_INSTALLED);
    assert_eq!(apply(&mut fs, &create), Err(Error::Limit));
    assert_eq!(fs.stat_path_nofollow(COPY), Err(FsError::NotFound));
    fs.remove_path("/home/user/Portable/t0.exe").unwrap();
    fs.install_version(
        "/home/user/Portable/data",
        Arc::new(alloc::vec![0; MAX_TOTAL]),
    )
    .unwrap();
    assert_eq!(apply(&mut fs, &create), Err(Error::Limit));
    assert_eq!(fs.stat_path_nofollow(COPY), Err(FsError::NotFound));
    let remove = change(&fs, "/home/user/Portable/t1.exe");
    apply(&mut fs, &remove).unwrap();
    assert_eq!(catalog(&fs).unwrap().len(), MAX_INSTALLED - 2);
}
