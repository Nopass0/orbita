use super::*;

const OUT: u64 = 400;
const BAD_SEARCH: u64 = u64::MAX;

impl Command {
    fn wide(&mut self, name: &str) {
        let bytes: Vec<_> = name
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(self.mem.write(128, &bytes));
    }
    fn first(&mut self, mask: &str) -> u64 {
        self.wide(mask);
        self.invoke(WinCall::FindFirst, [128, OUT, 0, 0], 0)
    }
    fn next(&mut self, handle: u64) -> u64 {
        self.invoke(WinCall::FindNext, [handle, OUT, 0, 0], 0)
    }
    fn end(&mut self, handle: u64) -> u64 {
        self.invoke(WinCall::FindClose, [handle, 0, 0, 0], 0)
    }
    fn record(&self, name: &str, size: u32, attributes: u32) {
        let mut expected = [0; 592];
        expected[..4].copy_from_slice(&attributes.to_le_bytes());
        expected[32..36].copy_from_slice(&size.to_le_bytes());
        for (slot, unit) in expected[44..564]
            .chunks_exact_mut(2)
            .zip(name.encode_utf16())
        {
            slot.copy_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(self.mem.read(OUT, 592).unwrap(), expected);
    }
}

#[test]
fn found_names_open_real_files_and_cursors_survive_cwd_changes_and_copyout_faults() {
    let mut t = Command::new();
    t.fs.create_file_path("/home/user/docs/alpha.Pc", b"a\0b")
        .unwrap();
    t.fs.create_file_path("/home/user/docs/skip.txt", b"skip")
        .unwrap();
    t.mem.write(OUT, &[0xa5; 592]);
    let search = t.first("*.pc");
    assert_ne!(search, BAD_SEARCH);
    t.record("alpha.Pc", 3, 0x80);
    let file = t.invoke(WinCall::Open, [OUT + 44, 0x80000000, 7, 0], 3);
    assert_ne!(file, BAD_SEARCH);
    assert_eq!(t.invoke(WinCall::Read, [file, 80, 16, 68], 0), 1);
    assert_eq!(t.mem.read(80, 3), Some(&b"a\0b"[..]));
    assert_eq!(t.invoke(WinCall::Close, [file, 0, 0, 0], 0), 1);
    t.wide("..");
    assert_eq!(t.invoke(WinCall::SetCurrent, [128, 0, 0, 0], 0), 1);
    t.fs.create_file_path("/home/user/docs/файл.pc", b"after")
        .unwrap();
    assert_eq!(t.invoke(WinCall::FindNext, [search, 900, 0, 0], 0), 0);
    assert_eq!(t.error(), 998);
    assert_eq!(t.next(search), 1);
    t.record("файл.pc", 5, 0x80);
    assert_eq!(t.next(search), 0);
    assert_eq!(t.error(), 18);
    assert_eq!(t.end(search), 1);
}

#[test]
fn extended_search_distinguishes_case_directories_and_invalid_parameters() {
    let mut t = Command::new();
    t.fs.create_dir_all("/home/user/docs/Пакет").unwrap();
    t.fs.create_file_path("/home/user/docs/AA", b"").unwrap();
    t.fs.create_file_path("/home/user/docs/AA.txt", b"not extensionless")
        .unwrap();
    let short = t.first("A*.");
    assert_ne!(short, BAD_SEARCH);
    t.record("AA", 0, 0x80);
    assert_eq!(t.next(short), 0);
    assert_eq!(t.end(short), 1);
    t.wide(r"C:\docs\*.*");
    let args = [128, 1, OUT, 1];
    t.mem.write(48, &2u64.to_le_bytes());
    let search = t.invoke(WinCall::FindFirstEx, args, 0);
    assert_ne!(search, BAD_SEARCH);
    t.record("Пакет", 0, 0x10);
    assert_eq!(t.next(search), 0);
    assert_eq!(t.error(), 18);
    assert_eq!(t.end(search), 1);
    t.wide("п?кет");
    t.mem.write(48, &1u64.to_le_bytes());
    assert_eq!(t.invoke(WinCall::FindFirstEx, args, 0), BAD_SEARCH);
    assert_eq!(t.error(), 2);
    t.mem.write(48, &0u64.to_le_bytes());
    let search = t.invoke(WinCall::FindFirstEx, args, 0);
    assert_ne!(search, BAD_SEARCH);
    assert_eq!(t.end(search), 1);
    for (level, op, filter, flags) in [(2, 0, 0, 0u64), (1, 2, 0, 0), (0, 0, 1, 0), (0, 0, 0, 8)] {
        t.mem.write(48, &flags.to_le_bytes());
        assert_eq!(
            t.invoke(WinCall::FindFirstEx, [128, level, OUT, op], filter),
            BAD_SEARCH
        );
        assert_eq!(t.error(), 87);
    }
}

#[test]
fn live_search_never_returns_hidden_or_ambiguous_names_or_crosses_home() {
    let mut t = Command::new();
    for path in [
        "/home/user/.orbita-hidden.pc",
        "/home/user/ .orbita-test.pc",
        "/home/user/.browser-engine",
        "/home/user/a?.pc",
        "/home/user/a*.pc",
        r"/home/user/a\b.pc",
        "/home/user/literal.",
    ] {
        t.fs.create_file_path(path, b"private").unwrap();
    }
    // The shell trims trailing space. Store the literal name via the
    // native desktop path API so the test does not create a different file.
    DesktopFiles::bind(&mut t.fs, 1000)
        .unwrap()
        .open(
            "/home/user/data ",
            orbita_fs::AccessRequest::WRITE,
            Some(0o600),
            true,
            false,
            false,
        )
        .unwrap();
    let search = t.first(r"C:\*");
    assert_ne!(search, BAD_SEARCH);
    t.record("docs", 0, 0x10);
    assert_eq!(t.next(search), 0);
    assert_eq!(t.error(), 18);
    assert_eq!(t.end(search), 1);
    for (mask, error) in [
        ("..\\..\\*", 5),
        ("C:\\*.pc", 2),
        ("C:\\docs\\", 123),
        ("C:\\*\\*.pc", 123),
        ("D:\\*", 123),
        (r"\\machine\private\*", 123),
        ("missing\\*", 3),
    ] {
        assert_eq!(t.first(mask), BAD_SEARCH, "{mask}");
        assert_eq!(t.error(), error, "{mask}");
    }
    assert_eq!(t.first(&"a".repeat(260)), BAD_SEARCH);
    assert_eq!(t.error(), 206);
}

#[test]
fn search_tokens_are_local_typed_and_never_reused_after_close() {
    let mut t = Command::new();
    t.fs.create_file_path("/home/user/docs/doc", b"").unwrap();
    let file = t.invoke(WinCall::OpenA, [128, 0x80000000, 7, 0], 3);
    assert_ne!(file, BAD_SEARCH);
    t.wide("*");
    assert_eq!(
        t.invoke(WinCall::FindFirst, [128, 980, 0, 0], 0),
        BAD_SEARCH
    );
    assert_eq!(t.error(), 998);
    let search = t.first("*");
    assert_eq!(search, file + 1);
    let mut other = Command::new();
    assert_eq!(other.next(search), 0);
    assert_eq!(other.error(), 6);
    assert_eq!(other.end(search), 0);
    assert_eq!(other.error(), 6);
    assert_eq!(t.next(file), 0);
    assert_eq!(t.error(), 6);
    let transfers = t.transfers;
    assert_eq!(t.invoke(WinCall::Close, [search, 0, 0, 0], 0), 0);
    assert_eq!(t.error(), 6);
    assert_eq!(t.end(file), 0);
    assert_eq!(t.error(), 6);
    assert_eq!(t.invoke(WinCall::Close, [file, 0, 0, 0], 0), 1);
    assert_eq!(t.end(search), 1);
    assert_eq!(t.end(search), 0);
    assert_eq!(t.error(), 6);
    assert_eq!(t.transfers, transfers);
    assert_eq!(t.next(search), 0);
    assert_eq!(t.error(), 6);
    assert_ne!(t.first("*"), search);
}

#[test]
fn permission_revocation_replacement_and_login_changes_block_the_next_entry() {
    use orbita_fs::InodePermissions;
    for mode in 0..3 {
        let mut t = Command::new();
        let path = "/home/user/docs";
        t.fs.create_file_path("/home/user/docs/a", b"").unwrap();
        t.fs.create_file_path("/home/user/docs/b", b"").unwrap();
        let search = t.first("*");
        assert_ne!(search, BAD_SEARCH);
        match mode {
            0 => {
                t.fs.set_permissions_path(path, InodePermissions(0o444))
                    .unwrap()
            }
            1 => {
                t.fs.rename_path(path, "/home/user/other").unwrap();
                t.fs.create_dir_all(path).unwrap();
                t.fs.create_file_path("/home/user/docs/c", b"new").unwrap();
            }
            _ => t.fs.select_desktop_home(1000, [0; 16], false).unwrap(),
        }
        assert_eq!(t.next(search), 0);
        assert_eq!(t.error(), if mode == 0 { 5 } else { 6 });
        t.record("a", 0, 0x80);
        assert_eq!(t.end(search), 1);
    }
}

#[test]
fn a_reviewed_search_remains_confined_to_one_selected_document() {
    let (mut c, stack) = parameters();
    let task = crate::Task::new(
        "hello.exe",
        include_bytes!("../../../../../tests/examples/hello.exe").to_vec(),
        &[],
    )
    .unwrap()
    .with_input("selected.pc", b"one".to_vec())
    .unwrap();
    c.bind_windows(&stack, Some(&task)).unwrap();
    let mut t = Command::new();
    t.fs.create_file_path("/home/user/docs/other.pc", b"live")
        .unwrap();
    t.c = c;
    let search = t.first("*.pc");
    assert_ne!(search, BAD_SEARCH);
    t.record("selected.pc", 3, 1);
    assert_eq!(t.next(search), 0);
    assert_eq!(t.error(), 18);
    assert_eq!(t.end(search), 1);
    assert_eq!(t.transfers, 0);
}

#[test]
fn live_tokens_share_a_bounded_table_and_failures_do_not_consume_slots() {
    let mut t = Command::new();
    t.fs.create_file_path("/home/user/docs/doc", b"data")
        .unwrap();
    let mut handles = Vec::new();
    for _ in 0..256 {
        assert_eq!(t.first("missing"), BAD_SEARCH);
        assert_eq!(t.error(), 2);
        let handle = t.first("*");
        assert_ne!(handle, BAD_SEARCH);
        handles.push(handle);
    }
    assert_eq!(t.first("*"), BAD_SEARCH);
    assert_eq!(t.error(), 4);
    t.mem.write(128, b"doc\0");
    assert_eq!(
        t.invoke(WinCall::OpenA, [128, 0x40000000, 7, 0], 2),
        u64::MAX
    );
    assert_eq!(t.error(), 4);
    let old = handles.pop().unwrap();
    assert_eq!(t.end(old), 1);
    let file = t.invoke(WinCall::OpenA, [128, 0x80000000, 7, 0], 3);
    assert_ne!(file, u64::MAX);
    assert_ne!(file, old);
    assert_eq!(t.invoke(WinCall::Read, [file, 80, 8, 64], 0), 1);
    assert_eq!(t.mem.read(80, 4), Some(&b"data"[..]));
    for handle in handles {
        assert_eq!(t.end(handle), 1);
    }
}
