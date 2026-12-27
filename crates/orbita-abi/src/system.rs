//! Shared system inventory fields.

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
    /// Parse a summary from an OS_INFO response. Old kernels reporting only heap pages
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
