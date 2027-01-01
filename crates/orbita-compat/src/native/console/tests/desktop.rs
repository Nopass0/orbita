//! Only exercise import dispatch with synthetic frames. No client code runs.
use super::*;
use crate::native::{Stack, gate_return};
use orbita_fs::{BlockSize, DesktopFiles, FsCapabilities, MemoryVolume, VolumeId};

mod directories;
mod information;
mod moves;
mod names;
mod pointer;
mod resize;
mod search;
mod times;

struct Command {
    c: Console,
    mem: Memory,
    fs: MemoryVolume,
    transfers: u32,
}

fn parameters() -> (Console, Stack) {
    let mut c = windows();
    c.imports = vec![
        WinCall::OpenA,
        WinCall::Open,
        WinCall::Write,
        WinCall::Read,
        WinCall::Type,
        WinCall::Close,
        WinCall::Size,
        WinCall::Seek,
        WinCall::LastError,
        WinCall::Directory,
        WinCall::Information,
        WinCall::AttributesA,
        WinCall::FinalPathW,
        WinCall::FullPath,
        WinCall::SetCurrent,
        WinCall::FindFirst,
        WinCall::FindFirstEx,
        WinCall::FindNext,
        WinCall::FindClose,
        WinCall::MoveA,
        WinCall::MoveW,
        WinCall::MoveExA,
        WinCall::MoveExW,
        WinCall::GetFileTime,
        WinCall::SetFileTime,
        WinCall::SetEndOfFile,
        WinCall::InformationEx,
        WinCall::CreateDirectoryA,
        WinCall::CreateDirectoryW,
        WinCall::RemoveDirectoryA,
        WinCall::RemoveDirectoryW,
        WinCall::DeleteFileA,
        WinCall::DeleteFileW,
        WinCall::GetFileSize,
        WinCall::SetFilePointer,
        WinCall::DirectoryA,
        WinCall::FullPathA,
        WinCall::SetCurrentA,
        WinCall::FindFirstA,
        WinCall::FindFirstExA,
        WinCall::FindNextA,
    ];
    let stack = Stack::windows(b"hello.exe\0", &c.imports).unwrap();
    (c, stack)
}

impl Command {
    fn new() -> Self {
        let (mut c, stack) = parameters();
        c.bind_windows_desktop(&stack, "/home/user/docs").unwrap();
        let block_size = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(8),
            block_size,
            1024,
            FsCapabilities {
                block_size,
                features: &[],
            },
        );
        fs.create_dir_all("/home/user/docs").unwrap();
        let mut mem = Memory([0; 1024]);
        mem.write(128, b"doc\0");
        Self {
            c,
            mem,
            fs,
            transfers: 0,
        }
    }

    fn invoke(&mut self, call: WinCall, args: [u64; 4], fifth: u64) -> u64 {
        let id = self.c.imports.iter().position(|c| *c == call).unwrap() as u64;
        let pc = gate_return(false, self.c.imports.len(), id).unwrap();
        self.mem.write(40, &fifth.to_le_bytes());
        let action = if self.c.desktop_call(id, pc, args[0]) {
            self.transfers += 1;
            let mut view = DesktopFiles::bind(&mut self.fs, 1000).unwrap();
            self.c
                .windows_desktop(&mut self.mem, id, pc, 0, args, &mut view)
        } else {
            self.c.windows(&mut self.mem, id, pc, 0, args)
        };
        match action {
            Action::Resume(value) => value,
            Action::Exit(status) => panic!("unexpected exit {status}"),
        }
    }

    fn error(&mut self) -> u64 {
        self.invoke(WinCall::LastError, [0; 4], 0)
    }
}

#[test]
fn win64_live_file_io_shares_the_real_home_with_narrow_and_wide_names() {
    let mut t = Command::new();
    let path = "/home/user/docs/doc";
    assert_eq!(t.invoke(WinCall::Directory, [100, 500, 0, 0], 0), 7);
    let handle = t.invoke(WinCall::OpenA, [128, 0xc000_0000, 3, 0], 2);
    assert_ne!(handle, u64::MAX);
    assert_eq!(t.invoke(WinCall::Type, [handle, 0, 0, 0], 0), 1);
    t.mem.write(200, b"live");
    assert_eq!(t.invoke(WinCall::Write, [handle, 200, 4, 300], 0), 1);
    assert_eq!(t.fs.read_file_path(path).unwrap(), b"live");
    assert_eq!(t.invoke(WinCall::Size, [handle, 312, 0, 0], 0), 1);
    assert_eq!(&t.mem.0[312..320], &4u64.to_le_bytes());
    assert_eq!(t.invoke(WinCall::Seek, [handle, 1, 0, 0], 0), 1);
    assert_eq!(t.invoke(WinCall::Read, [handle, 360, 10, 300], 0), 1);
    assert_eq!(&t.mem.0[360..363], b"ive");
    assert_eq!(&t.mem.0[300..304], &3u32.to_le_bytes());
    assert_eq!(t.invoke(WinCall::Information, [handle, 384, 0, 0], 0), 1);
    assert_eq!(&t.mem.0[420..424], &4u32.to_le_bytes());
    let wide: Vec<u8> = "C:\\docs\\doc\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    t.mem.write(128, &wide);
    let h2 = t.invoke(WinCall::Open, [128, 0x8000_0000, 3, 0], 3);
    assert_ne!(h2, u64::MAX);
    assert_eq!(t.invoke(WinCall::Read, [h2, 360, 10, 300], 0), 1);
    assert_eq!(&t.mem.0[360..364], b"live");
    assert_eq!(t.invoke(WinCall::Close, [handle, 0, 0, 0], 0), 1);
    assert_eq!(t.invoke(WinCall::Type, [handle, 0, 0, 0], 0), 0);
    assert_eq!(t.error(), 6);
}

#[test]
fn invalid_imports_and_reviewed_commands_cannot_open_live_files() {
    let mut t = Command::new();
    let pc = gate_return(false, t.c.imports.len(), 0).unwrap();
    assert!(!t.c.desktop_call(0, pc + 1, 128));
    assert!(!t.c.desktop_call(2, pc + 32, 1));
    let mut view = DesktopFiles::bind(&mut t.fs, 1000).unwrap();
    assert_eq!(
        t.c.windows_desktop(
            &mut t.mem,
            0,
            pc + 1,
            0,
            [128, 0x4000_0000, 3, 0],
            &mut view
        ),
        Action::Exit(126)
    );
    t.c.uid = 1001;
    assert_eq!(
        t.c.windows_desktop(&mut t.mem, 0, pc, 0, [128, 0x4000_0000, 3, 0], &mut view),
        Action::Exit(126)
    );
    let (mut review, stack) = parameters();
    let task = crate::Task::new("hello.exe", b"review".to_vec(), &[]).unwrap();
    review.bind_windows(&stack, Some(&task)).unwrap();
    assert!(review.bind_windows_desktop(&stack, "/home/user").is_err());
    assert!(!review.desktop_call(0, pc, 128));
    let (mut short, stack) = parameters();
    short.ia32 = true;
    assert!(short.bind_windows_desktop(&stack, "/home/user").is_err());
}

#[test]
fn failed_share_permissions_and_bad_buffers_leave_existing_bytes_intact() {
    let mut t = Command::new();
    let path = "/home/user/docs/doc";
    t.fs.create_file_path(path, b"kept").unwrap();
    let h = t.invoke(WinCall::OpenA, [128, 0xc000_0000, 0, 0], 3);
    assert_ne!(h, u64::MAX);
    assert_eq!(
        t.invoke(WinCall::OpenA, [128, 0xc000_0000, 3, 0], 2),
        u64::MAX
    );
    assert_eq!(t.error(), 32);
    assert_eq!(t.invoke(WinCall::Write, [h, 128, 4, 1022], 0), 0);
    assert_eq!(t.error(), 998);
    assert_eq!(t.invoke(WinCall::Write, [h, 128, 4, 200], 20), 0);
    assert_eq!(t.error(), 87);
    assert_eq!(t.invoke(WinCall::Close, [h, 0, 0, 0], 0), 1);
    t.fs.set_permissions_path(path, orbita_fs::InodePermissions(0o444))
        .unwrap();
    assert_eq!(
        t.invoke(WinCall::OpenA, [128, 0x4000_0000, 3, 0], 2),
        u64::MAX
    );
    assert_eq!(t.error(), 5);
    t.fs.create_symlink_path("/home/user/docs/link", path)
        .unwrap();
    for name in [
        "link\0",
        "..\\..\\escape\0",
        "C:doc\0",
        "D:\\doc\0",
        "\\\\host\\file\0",
        "doc:alt\0",
    ] {
        t.mem.write(128, name.as_bytes());
        assert_eq!(
            t.invoke(WinCall::OpenA, [128, 0x4000_0000, 3, 0], 2),
            u64::MAX,
            "{name}"
        );
    }
    assert_eq!(t.fs.read_file_path(path).unwrap(), b"kept");
}

#[test]
fn working_directory_and_full_path_share_the_same_resolution_as_create_file() {
    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    }
    let mut t = Command::new();
    t.fs.create_dir_all("/home/user/docs/sub").unwrap();
    t.mem.write(150, &wide("sub"));
    t.mem.write(200, &wide("doc"));
    assert_eq!(t.invoke(WinCall::SetCurrent, [150, 0, 0, 0], 0), 1);
    assert_eq!(t.invoke(WinCall::FullPath, [200, 100, 400, 600], 0), 15);
    assert_eq!(&t.mem.0[400..432], wide("C:\\docs\\sub\\doc").as_slice());
    assert_eq!(&t.mem.0[600..608], &424u64.to_le_bytes());
    let fd = t.invoke(WinCall::OpenA, [128, 0x4000_0000, 3, 0], 1);
    assert_ne!(fd, u64::MAX);
    assert!(t.fs.read_file_path("/home/user/docs/sub/doc").is_ok());
    assert!(t.fs.read_file_path("/home/user/docs/doc").is_err());
    t.mem.write(128, b"doc\\\0");
    assert_eq!(
        t.invoke(WinCall::OpenA, [128, 0x4000_0000, 3, 0], 2),
        u64::MAX
    );
    assert_eq!(t.error(), 3);
    t.mem.write(150, &wide("..\\..\\.."));
    assert_eq!(t.invoke(WinCall::SetCurrent, [150, 0, 0, 0], 0), 0);
    assert_eq!(t.invoke(WinCall::Directory, [100, 400, 0, 0], 0), 11);
}

#[test]
fn first_existing_open_enforces_type_permissions_and_sharing() {
    let mut t = Command::new();
    let file = "/home/user/docs/doc";
    let read = [128, 0x8000_0000, 7, 0];
    assert_eq!(t.invoke(WinCall::OpenA, read, 3), u64::MAX);
    assert_eq!(t.error(), 2);
    t.fs.create_file_path(file, b"source").unwrap();
    t.fs.set_permissions_path(file, orbita_fs::InodePermissions(0o400))
        .unwrap();
    assert_eq!(t.invoke(WinCall::OpenA, [128, 0x4000_0000, 7, 0], 3), u64::MAX);
    assert_eq!(t.error(), 5);
    t.mem.write(128, b"C:/docs\0");
    assert_eq!(t.invoke(WinCall::OpenA, read, 3), u64::MAX);
    assert_eq!(t.error(), 5);
    t.mem.write(48, &0x0200_0000u64.to_le_bytes());
    let dir = t.invoke(WinCall::OpenA, read, 3);
    assert_ne!(dir, u64::MAX);
    assert_eq!(t.invoke(WinCall::Close, [dir, 0, 0, 0], 0), 1);

    let name: Vec<u8> = "doc\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    t.mem.write(128, &name);
    t.mem.write(48, &0x80u64.to_le_bytes());
    let first = t.invoke(WinCall::Open, [128, 0x8000_0000, 1, 0], 3);
    assert_ne!(first, u64::MAX);
    assert_eq!(t.invoke(WinCall::Open, [128, 0x4000_0000, 7, 0], 2), u64::MAX);
    assert_eq!(t.error(), 32);
    assert_eq!(t.invoke(WinCall::Read, [first, 320, 6, 409], 0), 1);
    assert_eq!(&t.mem.0[320..326], b"source");
}

#[test]
fn compatible_readers_never_hide_either_direction_of_a_sharing_conflict() {
    let mut t = Command::new();
    let path = "/home/user/docs/doc";
    t.fs.create_file_path(path, b"preserve").unwrap();
    assert!(t.mem.write(128, b"C:/docs\\doc\0"));
    let first = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 7, 0], 3);
    assert_ne!(first, u64::MAX);
    let mut blocker = 0;
    for index in 0..128 {
        let sharing = if index == 91 { 1 } else { 7 };
        let token = t.invoke(WinCall::OpenA, [128, 0x8000_0000, sharing, 0], 3);
        assert_ne!(token, u64::MAX);
        if sharing == 1 {
            blocker = token;
        }
    }
    let writer = [128, 0x4000_0000, 7, 0];
    assert_eq!(t.invoke(WinCall::OpenA, writer, 2), u64::MAX);
    assert_eq!(t.error(), 32);
    assert_eq!(t.fs.read_file_path(path).unwrap(), b"preserve");
    assert_eq!(t.invoke(WinCall::Close, [blocker, 0, 0, 0], 0), 1);
    assert_ne!(t.invoke(WinCall::OpenA, writer, 3), u64::MAX);
    assert_eq!(t.invoke(WinCall::OpenA, [128, 0x8000_0000, 1, 0], 3), u64::MAX);
    assert_eq!(t.error(), 32);
    assert_eq!(t.invoke(WinCall::Read, [first, 320, 8, 409], 0), 1);
    assert_eq!(&t.mem.0[320..328], b"preserve");
}

#[test]
fn winhome_file_sequence_uses_only_volume_operations() {
    let mut t = Command::new();
    t.fs.create_file_path("/home/user/docs/linresult", b"linux:data")
        .unwrap();
    t.mem.write(128, b"linresult\0");
    let name: Vec<u8> = "winresult\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    t.mem.write(160, &name);
    t.mem.write(200, b"windows:");
    let src = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 1, 0], 3);
    assert_eq!(t.invoke(WinCall::Read, [src, 256, 128, 224], 0), 1);
    assert_eq!(t.invoke(WinCall::Close, [src, 0, 0, 0], 0), 1);
    let dest = t.invoke(WinCall::Open, [160, 0x4000_0000, 1, 0], 1);
    assert_eq!(t.invoke(WinCall::Write, [dest, 200, 8, 224], 0), 1);
    assert_eq!(t.invoke(WinCall::Write, [dest, 256, 10, 224], 0), 1);
    assert_eq!(t.invoke(WinCall::Size, [dest, 240, 0, 0], 0), 1);
    assert_eq!(&t.mem.0[240..248], &18u64.to_le_bytes());
    assert_eq!(t.invoke(WinCall::Close, [dest, 0, 0, 0], 0), 1);
    assert_eq!(t.transfers, 6);
    assert_eq!(t.invoke(WinCall::Close, [dest, 0, 0, 0], 0), 0);
    assert_eq!(t.error(), 6);
    assert_eq!(t.transfers, 6);
    assert_eq!(
        t.fs.read_file_path("/home/user/docs/winresult").unwrap(),
        b"windows:linux:data"
    );
}

#[test]
fn a_win64_file_remains_busy_on_the_volume_until_both_local_tokens_close() {
    let mut t = Command::new();
    let path = "/home/user/docs/doc";
    let draft = "/home/user/docs/draft";
    t.fs.create_file_path(path, b"old").unwrap();
    t.fs.create_file_path(draft, b"new").unwrap();
    let first = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 3, 0], 3);
    let second = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 3, 0], 3);
    assert_ne!(first, u64::MAX);
    assert_ne!(second, u64::MAX);
    let transfers = t.transfers;
    for token in [first, second] {
        let mut peer = DesktopFiles::bind(&mut t.fs, 1000).unwrap();
        assert_eq!(
            peer.rename_file(draft, path, true, |_| false),
            Err(orbita_fs::FsError::Busy)
        );
        assert_eq!(peer.remove(path, false), Err(orbita_fs::FsError::Busy));
        assert_eq!(t.fs.read_file_path(path).unwrap(), b"old");
        assert_eq!(t.invoke(WinCall::Close, [token, 0, 0, 0], 0), 1);
        assert_eq!(t.transfers, transfers);
    }
    DesktopFiles::bind(&mut t.fs, 1000)
        .unwrap()
        .rename_file(draft, path, true, |_| false)
        .unwrap();
    assert_eq!(t.fs.read_file_path(path).unwrap(), b"new");
}

#[test]
fn win64_mixed_delete_sharing_blocks_rename_until_the_last_denial_closes() {
    let mut t = Command::new();
    let path = "/home/user/docs/doc";
    let draft = "/home/user/docs/draft";
    t.fs.create_file_path(path, b"old").unwrap();
    t.fs.create_file_path(draft, b"new").unwrap();
    let shared = t.invoke(WinCall::OpenA, [128, 0xc000_0000, 7, 0], 3);
    let first = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 3, 0], 3);
    let second = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 3, 0], 3);
    assert!([shared, first, second].into_iter().all(|h| h != u64::MAX));
    for handle in [first, second] {
        let mut peer = DesktopFiles::bind(&mut t.fs, 1000).unwrap();
        assert_eq!(
            peer.rename_posix(draft, path, true),
            Err(orbita_fs::FsError::Busy)
        );
        assert_eq!(
            peer.rename_posix(path, draft, true),
            Err(orbita_fs::FsError::Busy)
        );
        assert_eq!(peer.unlink_file(path), Err(orbita_fs::FsError::Busy));
        assert_eq!(t.invoke(WinCall::Close, [handle, 0, 0, 0], 0), 1);
    }
    DesktopFiles::bind(&mut t.fs, 1000)
        .unwrap()
        .rename_posix(draft, path, true)
        .unwrap();
    assert_eq!(t.invoke(WinCall::Read, [shared, 360, 10, 300], 0), 1);
    assert_eq!(&t.mem.0[360..363], b"old");
    t.mem.write(200, b"!");
    assert_eq!(t.invoke(WinCall::Write, [shared, 200, 1, 300], 0), 1);
    assert_eq!(t.invoke(WinCall::Size, [shared, 312, 0, 0], 0), 1);
    assert_eq!(&t.mem.0[312..320], &4u64.to_le_bytes());
    assert_eq!(t.invoke(WinCall::Information, [shared, 384, 0, 0], 0), 1);
    assert_eq!(&t.mem.0[424..428], &0u32.to_le_bytes());
    assert_eq!(t.invoke(WinCall::FinalPathW, [shared, 512, 100, 0], 0), 0);
    assert_eq!(t.error(), 2);
    let fresh = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 0, 0], 3);
    assert_ne!(fresh, u64::MAX);
    assert_eq!(t.invoke(WinCall::Information, [fresh, 384, 0, 0], 0), 1);
    assert_eq!(&t.mem.0[424..428], &1u32.to_le_bytes());
    assert_eq!(t.invoke(WinCall::Read, [fresh, 360, 10, 300], 0), 1);
    assert_eq!(&t.mem.0[360..363], b"new");
    assert_eq!(t.invoke(WinCall::Close, [shared, 0, 0, 0], 0), 1);
    assert_eq!(t.invoke(WinCall::Close, [fresh, 0, 0, 0], 0), 1);
    assert_eq!(t.fs.read_file_path(path).unwrap(), b"new");
}

#[test]
fn win64_shared_delete_unlink_keeps_only_the_granted_read_handle() {
    let mut t = Command::new();
    let path = "/home/user/docs/doc";
    t.fs.create_file_path(path, b"old").unwrap();
    let h = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 7, 0], 3);
    assert_ne!(h, u64::MAX);
    DesktopFiles::bind(&mut t.fs, 1000)
        .unwrap()
        .unlink_file(path)
        .unwrap();
    assert!(t.fs.stat_path(path).is_err());
    assert_eq!(t.invoke(WinCall::Write, [h, 200, 1, 300], 0), 0);
    assert_eq!(t.error(), 5);
    assert_eq!(t.invoke(WinCall::Read, [h, 360, 10, 300], 0), 1);
    assert_eq!(&t.mem.0[360..363], b"old");
    assert_eq!(t.invoke(WinCall::Close, [h, 0, 0, 0], 0), 1);
    assert!(t.fs.stat_path(path).is_err());
}
