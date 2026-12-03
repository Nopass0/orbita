#![no_std]
#![no_main]

use orbita_sdk::println;
use orbita_sdk::sys::fs;

/// Check exact short counts, empty files, and missing paths through the live syscall ABI.
fn check_fs_counts() -> bool {
    const FILE: &str = "/home/hello-count-smoke.tmp";
    const ABSENT_PATH: &str = "/home/hello-count-smoke.tmp/missing";
    let verify = || {
        for content in [&b""[..], &b"x"[..], &b"xy"[..], &b"four"[..]] {
            let mut buffer = [0xff; 4];
            if fs::write(FILE, content).is_err()
                || fs::read_into(FILE, &mut buffer) != Ok(content.len())
                || &buffer[..content.len()] != content
                || fs::read(FILE).as_deref() != Ok(content)
            {
                return false;
            }
            if content.is_empty() && fs::read_into(FILE, &mut []) != Ok(0) {
                return false;
            }
        }
        let mut too_short = [0xff; 1];
        let missing = fs::read("/home/.hello-count-smoke-missing");
        fs::read_into(FILE, &mut too_short) == Err(fs::FsError::BufferTooSmall)
            && too_short == [0xff]
            && matches!(missing, Err(fs::FsError::NotFound))
            && fs::list_dir("/home").is_ok_and(|entries| {
                entries.iter().any(|name| name == "hello-count-smoke.tmp")
            })
            && fs::list_dir(ABSENT_PATH).is_err()
    };
    // Do not overwrite an existing user file in a manually run example.
    if fs::read(FILE) != Err(fs::FsError::NotFound) {
        return false;
    }
    let passed = verify();
    let cleaned = fs::delete(FILE).is_ok();
    passed && cleaned
}

orbita_sdk::entry! {
    fn main() -> i32 {
        println!("hello from a native rust app on orbita");
        if fs::write("/home/hello-note.txt", b"written by native app hello").is_ok() {
            println!("wrote /home/hello-note.txt");
        }
        if let Ok(readback) = fs::read_text("/home/hello-note.txt") {
            println!("read back: {readback}");
        }
        if check_fs_counts() {
            println!("signed filesystem count smoke passed");
            0
        } else {
            println!("signed filesystem count smoke failed");
            1
        }
    }
}
