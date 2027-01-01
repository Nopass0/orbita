//! Process-local A and W calls use one live OrbitaFS directory.
use super::*;
use WinCall::{Directory, DirectoryA, FullPath, FullPathA, SetCurrent, SetCurrentA};

const IN: u64 = 240;
const OUT: u64 = 512;
const PART: u64 = 768;

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[test]
fn utf8_cwd_size_and_file_part_count_bytes_across_calls() {
    let mut t = Command::new();
    t.fs.create_dir_all("/home/user/docs/тест🪐").unwrap();
    t.mem.write(IN, "тест🪐\0".as_bytes());
    assert_eq!(t.invoke(SetCurrentA, [IN, 0, 0, 0], 0), 1);
    let cwd = "C:\\docs\\тест🪐";
    let bytes = cwd.len() as u64;
    t.mem.write(OUT, &[0x5a; 128]);
    assert_eq!(t.invoke(DirectoryA, [bytes, OUT, 0, 0], 0), bytes + 1);
    assert_eq!(t.mem.read(OUT, 128).unwrap(), &[0x5a; 128]);
    assert_eq!(t.invoke(DirectoryA, [bytes + 1, OUT, 0, 0], 0), bytes);
    assert_eq!(t.mem.read(OUT, cwd.len()).unwrap(), cwd.as_bytes());
    assert_eq!(t.mem.read(OUT + bytes, 2).unwrap(), &[0, 0x5a]);
    assert_eq!(
        t.invoke(Directory, [64, OUT, 0, 0], 0),
        cwd.encode_utf16().count() as u64
    );
    assert_eq!(t.mem.read(OUT, wide(cwd).len()).unwrap(), wide(cwd));

    let name = "файл.txt\0";
    let full = "C:\\docs\\тест🪐\\файл.txt\0";
    t.mem.write(IN, name.as_bytes());
    t.mem.write(PART, &[0x55; 8]);
    t.mem.write(OUT, &[0xff; 64]);
    let n = full.len() as u64;
    assert_eq!(t.invoke(FullPathA, [IN, n - 1, OUT, PART], 0), n);
    assert_eq!(t.mem.read(PART, 8).unwrap(), &[0x55; 8]);
    assert_eq!(t.mem.read(OUT, 64).unwrap(), &[0xff; 64]);
    assert_eq!(t.invoke(FullPathA, [IN, n, OUT, PART], 0), n - 1);
    assert_eq!(t.mem.read(OUT, full.len()).unwrap(), full.as_bytes());
    assert_eq!(
        t.mem.read(PART, 8).unwrap(),
        &(OUT + bytes + 1).to_le_bytes()
    );
    let h = t.invoke(WinCall::OpenA, [OUT, 0x4000_0000, 7, 0], 1);
    assert_ne!(h, u64::MAX);
    assert!(
        t.fs.read_file_path("/home/user/docs/тест🪐/файл.txt")
            .is_ok()
    );
    t.mem.write(IN, &wide(".."));
    assert_eq!(t.invoke(SetCurrent, [IN, 0, 0, 0], 0), 1);
    assert_eq!(t.invoke(DirectoryA, [12, OUT, 0, 0], 0), 7);
    assert_eq!(t.mem.read(OUT, 8).unwrap(), b"C:\\docs\0");
}

#[test]
fn root_and_directory_suffix_have_no_leaf_in_either_encoding() {
    let mut t = Command::new();
    for (src, expected) in [("c:/", "C:\\"), ("sub/", "C:\\docs\\sub\\")] {
        for (api, input, path, unit) in [
            (
                FullPathA,
                [src.as_bytes(), &[0]].concat(),
                [expected.as_bytes(), &[0]].concat(),
                1,
            ),
            (FullPath, wide(src), wide(expected), 2),
        ] {
            t.mem.write(IN, &input);
            t.mem.write(PART, &[0xfe; 8]);
            let n = (path.len() / unit) as u64;
            assert_eq!(t.invoke(api, [IN, n, OUT, PART], 0), n - 1);
            assert_eq!(t.mem.read(PART, 8).unwrap(), &[0; 8]);
            assert_eq!(t.mem.read(OUT, path.len()).unwrap(), path);
        }
    }
}

#[test]
fn invalid_or_unavailable_names_do_not_change_the_selected_directory() {
    let mut t = Command::new();
    t.fs.create_file_path("/home/user/docs/file", b"data")
        .unwrap();
    for (name, error) in [
        (b"\xff\0".as_slice(), 1113),
        (b"Z:\\x\0", 123),
        (b"..\\..\0", 5),
        (b"file\0", 5),
        (b"none\0", 2),
    ] {
        t.mem.write(IN, name);
        assert_eq!(t.invoke(SetCurrentA, [IN, 0, 0, 0], 0), 0);
        assert_eq!(t.error(), error);
        assert_eq!(t.invoke(DirectoryA, [10, OUT, 0, 0], 0), 7);
        assert_eq!(t.mem.read(OUT, 8).unwrap(), b"C:\\docs\0");
    }
    t.fs.set_permissions_path("/home/user/docs/file", orbita_fs::InodePermissions(0o700))
        .unwrap();
    t.mem.write(IN, b"file\0");
    assert_eq!(t.invoke(SetCurrentA, [IN, 0, 0, 0], 0), 0);
    assert_eq!(t.error(), 3);
    assert_eq!(t.invoke(DirectoryA, [10, OUT, 0, 0], 0), 7);
    assert_eq!(t.mem.read(OUT, 8).unwrap(), b"C:\\docs\0");
}
