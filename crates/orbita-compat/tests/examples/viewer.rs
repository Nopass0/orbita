//! Standalone Win64 document reader for scripts/qemu-compat-window.py.
//! This sample expects the literal command "viewer.exe source.txt". It
//! keeps one read-only handle open across a native MessageBoxW and writes
//! the next chunk to stdout only after the user chooses OK.
#![no_std]

use core::mem::MaybeUninit;

unsafe extern "system" {
    fn GetCommandLineW() -> *const u16;
    fn GetLastError() -> u32;
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        attributes: usize,
        disposition: u32,
        flags: u32,
        template: usize,
    ) -> usize;
    fn ReadFile(handle: usize, data: *mut u8, bytes: u32, read: &mut u32, extra: usize) -> i32;
    fn CloseHandle(handle: usize) -> i32;
    fn MessageBoxW(owner: usize, body: *const u16, title: *const u16, flags: u32) -> i32;
    fn GetStdHandle(which: u32) -> usize;
    fn WriteFile(
        handle: usize,
        data: *const u8,
        bytes: u32,
        written: &mut u32,
        extra: usize,
    ) -> i32;
    fn ExitProcess(status: u32) -> !;
}

const fn wide<const N: usize>(text: &[u8; N]) -> [u16; N] {
    let mut result = [0; N];
    let mut i = 0;
    while i < N {
        result[i] = text[i] as u16;
        i += 1;
    }
    result
}

const HIDDEN: &[u16] = &wide(b"unshared.txt\0");
const QUESTION: &[u16] = &wide(b"Read the rest of this document?\0");
const READ: u32 = 0x8000_0000;
const WRITE: u32 = 0x4000_0000;
const INVALID: usize = usize::MAX;

#[unsafe(no_mangle)]
pub extern "system" fn WinMainCRTStartup() -> ! {
    // SAFETY: GetCommandLineW returns the process's terminated UTF-16
    // command. Stop on the first mismatch, including a premature NUL.
    // The two constants are terminated. Synchronous calls borrow only live
    // storage. Only bytes initialized by ReadFile reach the output.
    unsafe {
        let args = GetCommandLineW();
        if args.is_null() {
            ExitProcess(10);
        }
        for (i, &byte) in b"viewer.exe source.txt\0".iter().enumerate() {
            if *args.add(i) != byte as u16 {
                ExitProcess(11);
            }
        }
        let name = args.add(b"viewer.exe ".len());
        // OPEN_EXISTING cannot create a sibling even if the caller errs.
        if CreateFileW(HIDDEN.as_ptr(), READ, 1, 0, 3, 0x80, 0) != INVALID || GetLastError() != 2 {
            ExitProcess(12);
        }
        if CreateFileW(name, WRITE, 1, 0, 3, 0x80, 0) != INVALID || GetLastError() != 5 {
            ExitProcess(13);
        }
        let file = CreateFileW(name, READ, 1, 0, 3, 0x80, 0);
        if file == INVALID {
            ExitProcess(14);
        }
        let mut buffer = MaybeUninit::<[u8; 512]>::uninit();
        let data = buffer.as_mut_ptr().cast::<u8>();
        let mut count = 0;
        for _ in 0..32 {
            if ReadFile(file, data, 512, &mut count, 0) == 0 || count != 512 {
                ExitProcess(15);
            }
        }
        if MessageBoxW(0, QUESTION.as_ptr(), name, 1) != 1 {
            CloseHandle(file);
            ExitProcess(2);
        }
        if ReadFile(file, data, 512, &mut count, 0) == 0 || count == 0 || count > 512 {
            ExitProcess(16);
        }
        if CloseHandle(file) == 0 {
            ExitProcess(17);
        }
        let mut written = 0;
        if WriteFile(GetStdHandle(-11_i32 as u32), data, count, &mut written, 0) == 0
            || written != count
        {
            ExitProcess(18);
        }
        ExitProcess(0);
    }
}
