//! Kernel/OS information (ABI v2 syscall transport).
use alloc::string::String;
use alloc::vec::Vec;
#[allow(unused_imports)]
use alloc::vec;

use crate::abi::{self, nr};

/// Kernel/OS summary (version, renderer, memory, CPUs).
pub fn info() -> String {
    let probe = abi::call(nr::OS_INFO, 0, 0, 0, 0) as i64;
    if probe < 0 {
        return String::new();
    }
    let mut buffer: Vec<u8> = vec![0u8; probe as usize];
    let filled = abi::call(nr::OS_INFO, buffer.as_mut_ptr() as u64, buffer.len() as u64, 0, 0) as i64;
    if filled < 0 {
        return String::new();
    }
    buffer.truncate(filled as usize);
    String::from_utf8_lossy(&buffer).into_owned()
}

/// Physical RAM and the boot-time free pool have different meanings.
/// Neither value is the size of the kernel allocator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ram {
    /// Total capacity of populated system memory devices reported by firmware, in KiB.
    Installed(u64),
    /// RAM available to the frame allocator before allocation, in KiB.
    BootUsable(u64),
}

impl Ram {
    /// Parse a summary from [info]. Old kernels reporting only heap pages
    /// provide no physical capacity information.
    pub fn from_info(raw: &str) -> Option<Self> {
        let mut usable = None;
        for pair in raw.split('|') {
            if let Some((key, value)) = pair.split_once('=')
                && let Ok(kib) = value.trim().parse::<u64>()
                && kib > 0
            {
                match key.trim() {
                    "ram_kib" => return Some(Self::Installed(kib)),
                    "usable_kib" => usable = Some(Self::BootUsable(kib)),
                    _ => {}
                }
            }
        }
        usable
    }

    /// Number of complete mebibytes of this kind of memory.
    pub const fn mib(self) -> u64 {
        match self {
            Self::Installed(kib) | Self::BootUsable(kib) => kib / 1024,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_report_does_not_mix_allocator_and_machine_capacity() {
        assert_eq!(Ram::from_info("heap_pages=32768"), None);
        assert_eq!(Ram::from_info("ram_kib=0 | usable_kib=bad"), None);
        let ram = Ram::from_info("usable_kib=340122 | heap_pages=32768 | ram_kib=524288");
        assert_eq!(ram, Some(Ram::Installed(524288)));
        assert_eq!(ram.unwrap().mib(), 512);
        let boot = Ram::from_info("ram_kib=? | usable_kib=347636");
        assert_eq!(boot, Some(Ram::BootUsable(347636)));
        assert_eq!(boot.unwrap().mib(), 339);
    }
}
