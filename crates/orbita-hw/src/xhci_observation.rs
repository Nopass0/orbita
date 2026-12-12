//! Copied, diagnostic xHCI metadata for crossing the firmware lifetime boundary.
//!
//! A match neither maps an aperture nor authorizes use of the controller.

use crate::{
    PciAddress, PciDevice, XhciPciProbe, probe_xhci_pci,
    xhci_layout::{self, XhciLayout},
};

/// An observation for the QEMU xHCI endpoint, with no firmware handles or MMIO references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    address: PciAddress,
    bar_base: u64,
    aperture_len: usize,
    layout: XhciLayout,
}

impl Observation {
    /// Validates a copied `prefix` against the firmware-reported BAR length
    /// and assigned 64-bit BAR0 words. The result describes a segment-zero
    /// endpoint; no firmware memory or mapped registers are retained.
    ///
    /// Returns `None` for unsupported BDF, BAR kind, invalid/unaligned
    /// aperture, address overflow or invalid capability layout.
    pub fn new(
        address: PciAddress,
        bar_low: u32,
        bar_high: u32,
        aperture_len: usize,
        prefix: &[u8],
    ) -> Option<Self> {
        if address.segment != 0 || address.device > 31 || address.function > 7
            || bar_low & 7 != 4 || !aperture_len.is_power_of_two()
        {
            return None;
        }
        let bar_base = (u64::from(bar_high) << 32) | u64::from(bar_low & !0xf);
        let length = u64::try_from(aperture_len).ok()?;
        if bar_base == 0 || bar_base & (length - 1) != 0 {
            return None;
        }
        bar_base.checked_add(length)?;
        let layout = xhci_layout::decode(prefix, aperture_len).ok()?;
        Some(Self { address, bar_base, aperture_len, layout })
    }

    /// Returns the copied segment/bus/device/function for diagnostics.
    pub const fn address(&self) -> PciAddress {
        self.address
    }

    /// Return the validated physical BAR base and length in bytes.
    /// These copied scalars neither hold a pointer nor authorize MMIO access.
    pub const fn bar_window(&self) -> (u64, usize) {
        (self.bar_base, self.aperture_len)
    }

    /// Returns the validated, copied capability layout.
    pub const fn layout(&self) -> &XhciLayout {
        &self.layout
    }

    /// Compares `device` with this observation: exact BDF and QEMU identity,
    /// xHCI class, endpoint type, and assigned 64-bit BAR0 base. A known
    /// kernel BAR size must agree; zero denotes an unmeasured size.
    ///
    /// True only makes the metadata comparable. It does not check device
    /// ownership, active decoding, safe mapping, DMA or interrupts.
    pub fn matches_inventory(&self, device: &PciDevice) -> bool {
        if device.address != self.address || device.vendor_device_id() != (0x1b36, 0x000d) {
            return false;
        }
        matches!(probe_xhci_pci(device), XhciPciProbe::Candidate(bar)
            if bar.base == self.bar_base && (bar.size == 0 || Some(bar.size) == u64::try_from(self.aperture_len).ok()))
    }
}

#[cfg(test)]
mod tests;
