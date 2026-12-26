use alloc::string::String;
use core::fmt::Write;

pub fn format_bytes(bytes: u64) -> String {
    let mut output = String::new();
    let mib = bytes / (1024 * 1024);
    let kib = (bytes % (1024 * 1024)) / 1024;
    let _ = write!(&mut output, "{mib} MiB {kib} KiB");
    output
}

/// Size of installed RAM for the system panels. The firmware memory-map
/// total includes MMIO apertures, firmware and reserved address space and
/// can be much larger than the installed DIMMs. When the inventory is
/// missing or impossible, usable pages provide only a lower bound.
pub fn ram_capacity(installed: Option<u64>, usable: u64) -> String {
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    let known = installed.filter(|&n| n >= MIB && n >= usable);
    let bytes = known.unwrap_or(usable);
    if bytes < MIB {
        return String::from("—");
    }
    let mut text = String::new();
    if known.is_none() {
        text.push_str("≥ ");
    }
    if bytes.is_multiple_of(GIB) {
        let _ = write!(text, "{} GiB", bytes / GIB);
    } else {
        let _ = write!(text, "{} MiB", bytes / MIB);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::ram_capacity;
    const MIB: u64 = 1 << 20;

    #[test]
    fn capacity_uses_installed_memory_without_counting_pci_address_space() {
        assert_eq!(
            ram_capacity(Some(1024 * MIB), 719 * MIB + 492 * 1024),
            "1 GiB"
        );
        assert_eq!(ram_capacity(Some(1536 * MIB), 1200 * MIB), "1536 MiB");
        assert_eq!(ram_capacity(Some(32 << 30), 29 << 30), "32 GiB");
    }

    #[test]
    fn memory_fallback_never_presents_free_pages_as_installed_ram() {
        assert_eq!(ram_capacity(None, 719 * MIB + 492 * 1024), "≥ 719 MiB");
        assert_eq!(ram_capacity(Some(32 * MIB), 1024 * MIB), "≥ 1 GiB");
        assert_eq!(ram_capacity(Some(0), 0), "—");
    }
}
