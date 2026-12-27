use super::*;
use crate::Platform;
use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

const LINUX: &[u8] = include_bytes!("../../../../../assets/test-kit/hello.orbimg");
const RAW: &[u8] = include_bytes!("../../../tests/examples/hello.elf");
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
    assert_eq!(linux.target(), "/home/user/Portable/hello.orbimg");
    assert_eq!(windows.target(), COPY);
    assert_eq!(fs.stat_path_nofollow(DIRECTORY), Err(FsError::NotFound));
    apply(&mut fs, &windows).unwrap();
    apply(&mut fs, &linux).unwrap();
    assert_eq!(catalog(&fs).unwrap(), ["hello.exe", "hello.orbimg"]);
    assert!(Arc::ptr_eq(
        &fs.file_version(SOURCE).unwrap(),
        &fs.file_version(COPY).unwrap()
    ));
    fs.replace_file_path(SOURCE, b"replacement").unwrap();
    fs.remove_path("/home/user/hello").unwrap();
    let pe = review(&fs, COPY).unwrap();
    let native = review(&fs, linux.target()).unwrap();
    assert_eq!(pe.task.run().unwrap().stdout, "Hello from Windows\r\n");
    assert_eq!(native.info.title(), "ORBIMG · Linux");
    assert_eq!(native.info.mapped, 3 * 4096);
    let image = native.task.native_image().unwrap().unwrap();
    assert!(matches!(image, alloc::borrow::Cow::Borrowed(_)));
    assert_eq!(&*image, crate::native::image::import(RAW).unwrap());
    assert!(!image.windows(4).any(|s| s == b"\x7fELF"));
    let remove = pe.portable.unwrap();
    assert!(remove.removing());
    apply(&mut fs, &remove).unwrap();
    assert_eq!(apply(&mut fs, &remove), Err(Error::Changed));
    assert_eq!(fs.read_file_path(SOURCE).unwrap(), b"replacement");
    assert_eq!(catalog(&fs).unwrap(), ["hello.orbimg"]);
}

#[test]
fn imported_programs_are_pinned_to_the_review_and_never_overwrite_another_file() {
    let mut fs = volume();
    let path = "/home/user/example.orbimg";
    fs.create_file_path(path, LINUX).unwrap();
    let stale = change(&fs, path);
    assert_eq!(stale.target(), "/home/user/Portable/example.orbimg");
    fs.replace_file_path(path, LINUX).unwrap();
    assert_eq!(apply(&mut fs, &stale), Err(Error::Changed));
    assert_eq!(fs.stat_path_nofollow(DIRECTORY), Err(FsError::NotFound));
    let install = change(&fs, path);
    fs.create_dir_all(DIRECTORY).unwrap();
    let occupied = "/home/user/Portable/EXAMPLE.ORBIMG";
    fs.create_file_path(occupied, b"mine").unwrap();
    assert_eq!(apply(&mut fs, &install), Err(Error::Installed));
    assert_eq!(fs.read_file_path(occupied).unwrap(), b"mine");
    fs.remove_path(occupied).unwrap();
    apply(&mut fs, &install).unwrap();
    let removal = change(&fs, install.target());
    assert!(removal.removing());
    apply(&mut fs, &removal).unwrap();
    assert!(catalog(&fs).unwrap().is_empty());
    assert_eq!(fs.read_file_path(path).unwrap(), LINUX);
}

#[test]
fn old_sources_remain_on_disk_and_cannot_enter_review_or_the_catalog() {
    let mut fs = volume();
    fs.create_dir_all(DIRECTORY).unwrap();
    for file in ["hello.elf", "renamed.exe", "renamed.orbimg", "bare"] {
        let path = format!("{DIRECTORY}/{file}");
        fs.create_file_path(&path, RAW).unwrap();
        assert!(matches!(review(&fs, &path), Err(Error::Format)));
        assert!(catalog(&fs).unwrap().is_empty());
        assert_eq!(fs.read_file_path(&path).unwrap(), RAW);
    }
    assert!(!crate::candidate("hello.ElF"));
    assert!(crate::candidate("hello.OrBiMg"));
}

#[test]
fn checked_images_retain_their_abi_and_version_and_only_console_files_can_be_installed() {
    for (input, platform) in [(RAW, Platform::Linux), (WINDOWS, Platform::Windows)] {
        let mut fs = volume();
        let data = crate::native::image::import(input).unwrap();
        let path = "/home/user/cmd.orbimg";
        fs.create_file_path(path, &data).unwrap();
        let snapshot = review(&fs, path).unwrap();
        assert_eq!(snapshot.info.platform, platform);
        assert!(snapshot.info.orbimg);
        assert_eq!(snapshot.info.imports.is_empty(), platform == Platform::Linux);
        let receipt = snapshot.portable.unwrap();
        apply(&mut fs, &receipt).unwrap();
        assert_eq!(catalog(&fs).unwrap(), ["cmd.orbimg"]);
        assert!(Arc::ptr_eq(&fs.file_version(path).unwrap(), &fs.file_version(receipt.target()).unwrap()));
        fs.replace_file_path(path, &data[..data.len() - 1]).unwrap();
        assert!(review(&fs, path).is_err());
        let mut wrong = data;
        wrong[6] = 5;
        fs.replace_file_path(path, &wrong).unwrap();
        assert!(review(&fs, path).is_err());
    }
}

#[test]
fn review_counts_zero_fill_and_the_complete_installed_basename() {
    let mut fs = volume();
    let mut image = crate::native::image::import(RAW).unwrap();
    let path = "/home/user/limit.orbimg";
    let last = 32 + 2 * 16;
    image[last + 8..last + 12].copy_from_slice(&(crate::MAX_IMAGE as u32).to_le_bytes());
    assert!(crate::native::image::read(&image).is_ok());
    fs.create_file_path(path, &image).unwrap();
    assert!(matches!(review(&fs, path), Err(Error::Limit)));
    let too_long = format!("/home/user/{}", "x".repeat(122));
    fs.create_file_path(&too_long, LINUX).unwrap();
    assert!(review(&fs, &too_long).unwrap().portable.is_none());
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
        "fake.orbimg",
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
