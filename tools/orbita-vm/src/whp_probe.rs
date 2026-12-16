//! Explicit read-only Windows Hypervisor Platform capability probe.
//! It never creates a partition, maps memory, or runs guest code.

#[cfg(any(test, all(target_os = "windows", target_arch = "x86_64")))]
fn decode_presence(hresult: i32, written: u32, output: u64) -> Result<bool, String> {
    // Microsoft documents S_OK and the BOOL member for this capability.
    if hresult != 0 {
        return Err(format!(
            "WHvGetCapability failed (HRESULT 0x{:08X})",
            hresult as u32
        ));
    }
    if written != size_of::<i32>() as u32 {
        return Err(format!(
            "WHvGetCapability: unexpected BOOL byte count ({written})"
        ));
    }
    Ok(output as u32 != 0)
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod windows {
    use super::decode_presence;
    use std::{ffi::c_void, io, mem::transmute, ptr::null_mut};

    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    const WHV_CAPABILITY_HYPERVISOR_PRESENT: i32 = 0;

    type ModuleHandle = *mut c_void;
    type FarProc = unsafe extern "system" fn() -> isize;
    type GetCapability = unsafe extern "system" fn(i32, *mut c_void, u32, *mut u32) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> ModuleHandle;
        fn FreeLibrary(module: ModuleHandle) -> i32;
        fn GetProcAddress(module: ModuleHandle, name: *const u8) -> Option<FarProc>;
    }

    struct Module(ModuleHandle);

    impl Drop for Module {
        fn drop(&mut self) {
            // SAFETY: a non-null handle from LoadLibraryExW is owned by this value.
            unsafe { FreeLibrary(self.0) };
        }
    }

    pub(super) fn hypervisor_present() -> Result<bool, String> {
        let name: Vec<u16> = "WinHvPlatform.dll".encode_utf16().chain([0]).collect();
        // SAFETY: name is NUL terminated and live throughout the call. Use
        // System32 search only; never consult a project directory or PATH.
        let handle =
            unsafe { LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if handle.is_null() {
            return Err(format!(
                "could not load system WinHvPlatform.dll: {}",
                io::Error::last_os_error()
            ));
        }
        let module = Module(handle);
        // SAFETY: this process owns a live handle, and the symbol is a C string.
        let probe = unsafe { GetProcAddress(module.0, c"WHvGetCapability".as_ptr().cast()) }
            .ok_or_else(|| {
                format!(
                    "WHvGetCapability is unavailable: {}",
                    io::Error::last_os_error()
                )
            })?;
        // SAFETY: this is the named Platform API export, with the documented
        // x64 Windows ABI from WinHvPlatform.h; module outlives the call.
        let get: GetCapability = unsafe { transmute(probe) };
        let mut output = 0_u64;
        let mut written = 0_u32;
        // SAFETY: output is aligned and 8 writable bytes, written is writable
        // UINT32 storage. Both live for the synchronous capability query.
        let hresult = unsafe {
            get(
                WHV_CAPABILITY_HYPERVISOR_PRESENT,
                (&mut output as *mut u64).cast(),
                size_of::<u64>() as u32,
                &mut written,
            )
        };
        decode_presence(hresult, written, output)
    }
}

/// Reports whether Windows x86-64 exposes a running WHP hypervisor.
/// Non-Windows and architectures outside this pilot return a diagnostic.
pub(crate) fn hypervisor_present() -> Result<bool, String> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        windows::hypervisor_present()
    }
    #[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
    {
        Err("WHP capability probe is available only on Windows x86-64".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_success_with_a_complete_win32_bool() {
        assert_eq!(decode_presence(0, 4, 0xFFFF_FFFF_0000_0000), Ok(false));
        assert_eq!(decode_presence(0, 4, 1), Ok(true));
        assert_eq!(decode_presence(0, 4, u32::MAX as u64), Ok(true));
        for count in [0, 1, 3, 5, 8, u32::MAX] {
            assert!(decode_presence(0, count, 1).is_err());
        }
        for result in [1, -1, i32::MIN] {
            assert!(decode_presence(result, 4, 1).is_err());
        }
    }
}
