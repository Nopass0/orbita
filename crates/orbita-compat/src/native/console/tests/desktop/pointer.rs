//! The DWORD and LARGE_INTEGER APIs share one open-file cursor.
use super::*;

const PATH: &str = "/home/user/docs/doc";
const HIGH: u64 = 320;
const MAX: u64 = u32::MAX as u64;

fn setup() -> (Command, u64) {
    let mut cmd = Command::new();
    cmd.fs.create_file_path(PATH, b"sample").unwrap();
    let h = cmd.invoke(WinCall::OpenA, [128, 0xc000_0000, 7, 0], 3);
    assert_ne!(h, u64::MAX);
    (cmd, h)
}

fn position(t: &mut Command, h: u64) -> u64 {
    assert_eq!(t.invoke(WinCall::Seek, [h, 0, 512, 1], 0), 1);
    u64::from_le_bytes(t.mem.read(512, 8).unwrap().try_into().unwrap())
}

#[test]
fn split_size_and_signed_longs_share_the_live_cursor_after_unlink() {
    let (mut t, h) = setup();
    let mut view = DesktopFiles::bind(&mut t.fs, 1000).unwrap();
    view.unlink_file(PATH).unwrap();
    t.fs.create_file_path(PATH, b"replacement").unwrap();
    t.mem.write(HIGH, &[0xdc; 8]);
    assert_eq!(t.invoke(WinCall::GetFileSize, [h, HIGH, 0, 0], 0), 6);
    assert_eq!(
        t.mem.read(HIGH, 8).unwrap(),
        &[0, 0, 0, 0, 0xdc, 0xdc, 0xdc, 0xdc]
    );
    let seek = WinCall::SetFilePointer;
    // A LONG argument occupies only the low 32 bits of a Win64 register.
    assert_eq!(t.invoke(seek, [h, 0x78_ffff_fffe, 0, 2], 0), 4);
    assert_eq!(t.invoke(WinCall::GetFileSize, [h, 0, 0, 0], 0), 6);
    assert_eq!(position(&mut t, h), 4);
    assert_eq!(t.invoke(WinCall::Read, [h, 256, 2, 300], 0), 1);
    assert_eq!(t.mem.read(256, 2).unwrap(), b"le");
    assert_eq!(t.invoke(seek, [h, MAX, 0, 1], 0), 5);
    assert_eq!(t.invoke(WinCall::SetEndOfFile, [h, 0, 0, 0], 0), 1);
    assert_eq!(t.invoke(WinCall::GetFileSize, [h, HIGH, 0, 0], 0), 5);
    assert_eq!(t.fs.read_file_path(PATH).unwrap(), b"replacement");
}

#[test]
fn a_successful_all_ones_result_clears_last_error_and_carries_into_the_high_word() {
    let (mut t, h) = setup();
    let seek = WinCall::SetFilePointer;
    t.mem.write(HIGH, &[0; 4]);
    assert_eq!(t.invoke(seek, [h, MAX, 0, 0], 0), MAX);
    assert_eq!(t.error(), 131);
    assert_eq!(t.invoke(seek, [h, u64::MAX, HIGH, 0], 0), MAX);
    assert_eq!(t.error(), 0);
    assert_eq!(position(&mut t, h), MAX);
    assert_eq!(t.invoke(seek, [h, 1, 0, 1], 0), MAX);
    assert_eq!(t.error(), 87);
    assert_eq!(position(&mut t, h), MAX);
    assert_eq!(t.invoke(seek, [h, 2, HIGH, 1], 0), 1);
    assert_eq!(t.mem.read(HIGH, 4).unwrap(), &1u32.to_le_bytes());
    assert_eq!(position(&mut t, h), (1 << 32) + 1);
    t.mem.write(HIGH, &(-1i32).to_le_bytes());
    assert_eq!(t.invoke(seek, [h, 1, HIGH, 1], 0), 2);
    assert_eq!(t.mem.read(HIGH, 4).unwrap(), &[0; 4]);
    assert_eq!(position(&mut t, h), 2);
    assert_eq!(t.fs.read_file_path(PATH).unwrap(), b"sample");
}

#[test]
fn failed_size_and_seek_report_dword_sentinels_without_side_effects() {
    let (mut t, h) = setup();
    let seek = WinCall::SetFilePointer;
    assert_eq!(t.invoke(seek, [h, 2, 0, 0], 0), 2);
    t.mem.write(1021, b"end");
    t.mem.write(HIGH, &u32::MAX.to_le_bytes());
    for (api, args, error) in [
        (seek, [h, 0, HIGH, 1], 131),
        (seek, [h, 5, HIGH, 3], 87),
        (seek, [h, 2, 1021, 1], 998),
        (WinCall::GetFileSize, [h, 1021, 0, 0], 998),
    ] {
        assert_eq!(t.invoke(api, args, 0), MAX);
        assert_eq!(t.error(), error);
        assert_eq!(position(&mut t, h), 2);
        assert_eq!(t.mem.read(1021, 3).unwrap(), b"end");
        assert_eq!(t.mem.read(HIGH, 4).unwrap(), &[0xff; 4]);
    }
    assert_eq!(t.invoke(WinCall::Close, [h, 0, 0, 0], 0), 1);
    for token in [h, u64::MAX, 0] {
        for api in [WinCall::GetFileSize, seek] {
            assert_eq!(t.invoke(api, [token, HIGH, HIGH, 0], 0), MAX);
            assert_eq!(t.error(), 6);
            assert_eq!(t.mem.read(HIGH, 4).unwrap(), &[0xff; 4]);
        }
    }
}
