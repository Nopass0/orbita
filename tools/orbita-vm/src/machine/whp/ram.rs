//! Page-aligned, zeroed host pages. A partition owns a mapped region until
//! WHvUnmapGpaRange or partition deletion, including on early returns.
use super::Error;
use std::ptr::NonNull;

const PAGE: usize = 4096;
pub(super) struct Ram {
    pointer: NonNull<u8>,
    pub size: usize,
}

impl Ram {
    pub fn allocate(length: u64) -> Result<Self, Error> {
        let size = usize::try_from(length)?;
        if size == 0 || size > isize::MAX as usize || !size.is_multiple_of(PAGE) {
            return Err("WHP memory length must be a non-zero multiple of 4096".into());
        }
        let pointer = os::allocate(size)?;
        Ok(Self { pointer, size })
    }
    pub fn pointer(&self) -> *mut u8 {
        self.pointer.as_ptr()
    }
    pub fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: the whole block was committed, zeroed and bounds-checked.
        // The partition exposes no slices during WHvRunVirtualProcessor,
        // only before boot or when the single processor has already exited.
        unsafe { std::slice::from_raw_parts_mut(self.pointer(), self.size) }
    }
}
impl Drop for Ram {
    fn drop(&mut self) {
        // SAFETY: owner releases its original allocation exactly once.
        unsafe { os::release(self.pointer, self.size) };
    }
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod os {
    use super::*;
    use std::{io, ptr::null_mut};

    const MEM_COMMIT: u32 = 0x1000;
    const MEM_RESERVE: u32 = 0x2000;
    const MEM_RELEASE: u32 = 0x8000;
    const PAGE_READWRITE: u32 = 4;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(addr: *mut u8, bytes: usize, kind: u32, protection: u32) -> *mut u8;
        fn VirtualFree(addr: *mut u8, bytes: usize, kind: u32) -> i32;
    }

    pub(super) fn allocate(size: usize) -> Result<NonNull<u8>, Error> {
        // SAFETY: let Windows choose the aligned base. No mapping is
        // executable in the host, including the high guest image region.
        let base =
            unsafe { VirtualAlloc(null_mut(), size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
        NonNull::new(base).ok_or_else(|| {
            let error = io::Error::last_os_error();
            format!("VirtualAlloc({size}) for WHP failed: {error}").into()
        })
    }

    pub(super) unsafe fn release(pointer: NonNull<u8>, _size: usize) {
        // SAFETY: release the entire reservation, as required by MEM_RELEASE.
        unsafe { VirtualFree(pointer.as_ptr(), 0, MEM_RELEASE) };
    }
}

#[cfg(all(test, not(all(target_os = "windows", target_arch = "x86_64"))))]
mod os {
    use super::*;
    use std::alloc::{Layout, alloc_zeroed, dealloc};

    pub(super) fn allocate(size: usize) -> Result<NonNull<u8>, Error> {
        let layout = Layout::from_size_align(size, PAGE)?;
        // SAFETY: layout was checked and the requested size is nonzero.
        NonNull::new(unsafe { alloc_zeroed(layout) }).ok_or_else(|| "test allocation failed".into())
    }

    pub(super) unsafe fn release(pointer: NonNull<u8>, size: usize) {
        let layout = Layout::from_size_align(size, PAGE).expect("allocated page range");
        // SAFETY: matches the test allocation above.
        unsafe { dealloc(pointer.as_ptr(), layout) };
    }
}
