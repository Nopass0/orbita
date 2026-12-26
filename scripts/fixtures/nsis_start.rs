//! Startup for a freestanding, Unicode Win64 GUI with no CRT dependencies.
//! The MinGW WinMain wrapper supplies the command-line placeholder used
//! by this test application. The dialog procedure comes from upstream.
#![no_std]

unsafe extern "win64" {
    static __ImageBase: u8;
    fn WinMain(module: *const u8, old: usize, command: *mut u8, show: i32) -> i32;
    fn ExitProcess(code: u32) -> !;
}

#[unsafe(no_mangle)]
pub extern "win64" fn WinMainCRTStartup() -> ! {
    // SAFETY: The COFF linker supplies __ImageBase. The verified MinGW
    // WinMain wrapper ignores old and command and accepts SW_SHOWNORMAL.
    unsafe {
        let status = WinMain(&raw const __ImageBase, 0, core::ptr::null_mut(), 1);
        ExitProcess(status as u32)
    }
}
