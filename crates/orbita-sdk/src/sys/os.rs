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

pub use orbita_abi::system::Ram;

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
