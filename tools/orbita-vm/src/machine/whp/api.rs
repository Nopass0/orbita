//! Required WinHvPlatform.h entry points. Resolve from System32 for an
//! explicit WHP start, keeping the executable usable without that feature.
use super::{
    Error,
    abi::{Exit, Value},
};
use std::ffi::c_void;

pub(super) type Handle = *mut c_void;
pub(super) type Cancel = unsafe extern "system" fn(Handle, u32, u32) -> i32;
type Capability = unsafe extern "system" fn(u32, *mut u64, u32, *mut u32) -> i32;
type Create = unsafe extern "system" fn(*mut Handle) -> i32;
type Set = unsafe extern "system" fn(Handle, u32, *const u32, u32) -> i32;
type PartitionOp = unsafe extern "system" fn(Handle) -> i32;
type CreateVp = unsafe extern "system" fn(Handle, u32, u32) -> i32;
type DeleteVp = unsafe extern "system" fn(Handle, u32) -> i32;
type Map = unsafe extern "system" fn(Handle, *mut u8, u64, u64, u32) -> i32;
type Unmap = unsafe extern "system" fn(Handle, u64, u64) -> i32;
type Write = unsafe extern "system" fn(Handle, u32, *const u32, u32, *const Value) -> i32;
type Run = unsafe extern "system" fn(Handle, u32, *mut Exit, u32) -> i32;

pub(super) struct Api {
    pub capability: Capability,
    pub create: Create,
    pub set: Set,
    pub setup: PartitionOp,
    pub delete: PartitionOp,
    pub create_vp: CreateVp,
    pub delete_vp: DeleteVp,
    pub map: Map,
    pub unmap: Unmap,
    pub write: Write,
    pub run: Run,
    pub cancel: Cancel,
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    // Last owner of the DLL. Never unload while a pointer remains usable.
    pub(super) _module: Option<windows::Module>,
}

pub(super) fn check(operation: &str, hr: i32) -> Result<(), Error> {
    if hr == 0 {
        Ok(())
    } else {
        Err(format!("{operation} failed (HRESULT 0x{:08X})", hr as u32).into())
    }
}

impl Api {
    pub fn require_hypervisor(&self) -> Result<(), Error> {
        let mut value = 0_u64;
        let mut written = 0_u32;
        // SAFETY: The hypervisor-present capability (0) writes a Win32 BOOL.
        // Its storage is aligned and sized for the smallest WHV_CAPABILITY union.
        let result =
            unsafe { (self.capability)(0, &mut value, size_of::<u64>() as u32, &mut written) };
        check("WHvGetCapability", result)?;
        if written != 4 {
            return Err(format!("WHvGetCapability returned {written} bytes for a BOOL").into());
        }
        if value as u32 == 0 {
            return Err("WHP requires an active Windows hypervisor".into());
        }
        Ok(())
    }
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod windows {
    use super::*;
    use std::{ffi::CStr, io, ptr::null_mut};

    type Symbol = unsafe extern "system" fn() -> isize;
    const SYSTEM32: u32 = 0x0800;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
        fn GetProcAddress(module: Handle, name: *const u8) -> Option<Symbol>;
        fn FreeLibrary(module: Handle) -> i32;
    }

    pub(in super::super) struct Module(Handle);
    impl Drop for Module {
        fn drop(&mut self) {
            // SAFETY: one reference owned after successful LoadLibraryExW.
            unsafe { FreeLibrary(self.0) };
        }
    }

    impl Module {
        fn load() -> Result<Self, Error> {
            let dll: Vec<_> = "WinHvPlatform.dll".encode_utf16().chain([0]).collect();
            // SAFETY: terminated UTF-16 and null reserved file handle. Only
            // System32 is searched, never the guest or current directory.
            let handle = unsafe { LoadLibraryExW(dll.as_ptr(), null_mut(), SYSTEM32) };
            if handle.is_null() {
                return Err(format!(
                    "could not load system WinHvPlatform.dll: {}",
                    io::Error::last_os_error()
                )
                .into());
            }
            Ok(Self(handle))
        }
        fn symbol(&self, name: &CStr) -> Result<Symbol, Error> {
            // SAFETY: module stays loaded and the symbol name is a C literal.
            unsafe { GetProcAddress(self.0, name.as_ptr().cast()) }.ok_or_else(|| {
                let error = io::Error::last_os_error();
                format!("{} is unavailable: {error}", name.to_string_lossy()).into()
            })
        }
    }

    impl Api {
        pub(in super::super) fn load() -> Result<Self, Error> {
            let dll = Module::load()?;
            macro_rules! export {
                ($name:literal, $ty:ty) => {{
                    let address = dll.symbol($name)?;
                    // SAFETY: the named WinHvPlatform export has the exact
                    // documented x64 system ABI declared above. The Api owns
                    // the module for the lifetime of every active partition.
                    unsafe { std::mem::transmute::<Symbol, $ty>(address) }
                }};
            }
            Ok(Self {
                capability: export!(c"WHvGetCapability", Capability),
                create: export!(c"WHvCreatePartition", Create),
                set: export!(c"WHvSetPartitionProperty", Set),
                setup: export!(c"WHvSetupPartition", PartitionOp),
                delete: export!(c"WHvDeletePartition", PartitionOp),
                create_vp: export!(c"WHvCreateVirtualProcessor", CreateVp),
                delete_vp: export!(c"WHvDeleteVirtualProcessor", DeleteVp),
                map: export!(c"WHvMapGpaRange", Map),
                unmap: export!(c"WHvUnmapGpaRange", Unmap),
                write: export!(c"WHvSetVirtualProcessorRegisters", Write),
                run: export!(c"WHvRunVirtualProcessor", Run),
                cancel: export!(c"WHvCancelRunVirtualProcessor", Cancel),
                _module: Some(dll),
            })
        }
    }
}
