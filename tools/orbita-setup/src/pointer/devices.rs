//! USB interface inventory, independent of names and serial numbers.
use alloc::vec::Vec;

/// Public USB interface descriptor fields only.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Interface {
    /// USB vendor ID.
    pub vendor: u16,
    /// USB product ID.
    pub product: u16,
    /// Interface on the (possibly composite) device.
    pub number: u8,
    /// USB class, subclass, protocol.
    pub kind: [u8; 3],
}

impl Interface {
    /// Limit firmware binding requests to HID boot mice. Keyboard, vendor
    /// control, radio and storage interfaces on the same receiver stay alone.
    pub fn boot_mouse(self) -> bool {
        self.kind == [3, 1, 2]
    }
    /// Only boot mice and non-boot HID collections may be probed.
    /// Non-boot HID still needs a valid relative Mouse application.
    pub fn candidate(self) -> bool {
        matches!(self.kind, [3, 1, 2] | [3, 0, 0 | 2])
    }
    /// Razer vendor ID. No claim that a given radio is paired or awake.
    pub fn razer(self) -> bool {
        self.vendor == 0x1532
    }
    fn priority(self) -> (bool, bool, bool) {
        (!self.razer(), !self.boot_mouse(), self.kind[0] != 3)
    }
}

/// Source which actually produced the last pointer event.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Signal {
    /// No usable input yet.
    #[default]
    Waiting,
    /// Simple Pointer.
    Mouse,
    /// Absolute Pointer.
    Touch,
    /// A direct interrupt transfer from an unbound HID mouse.
    Usb(Interface),
}

/// Read-only diagnostics for the running setup session. Never persisted.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Report {
    /// Active GOP dimensions in pixels.
    pub screen: [usize; 2],
    /// Total Simple Pointer handles, including console multiplexers.
    pub relative: usize,
    /// Total Absolute Pointer handles.
    pub absolute: usize,
    /// Count of decoded HID mice without an active firmware driver.
    pub direct: usize,
    /// Firmware interfaces exposed over USB I/O.
    pub usb: Vec<Interface>,
    /// Source of actual movement or a button transition.
    pub signal: Signal,
    /// Whether the primary button is currently held.
    pub pressed: bool,
    /// Arrow-key pointer is active.
    pub keyboard: bool,
    /// Block wizard actions while the inspector is shown.
    pub inspecting: bool,
    /// Page of interfaces in the inspector.
    pub page: usize,
}

impl Report {
    /// Number of interface rows drawn at once.
    pub const ROWS: usize = 6;
    /// Bring boot mice and Razer HID receivers to the top without
    /// conflating distinct interfaces on the same composite device.
    pub fn organize(&mut self) {
        self.usb.sort_by_key(|d| d.priority());
        self.page = self.page.min(self.pages() - 1);
    }
    /// Always provide one page, including when USB I/O is unavailable.
    pub fn pages(&self) -> usize {
        self.usb.len().div_ceil(Self::ROWS).max(1)
    }
    /// Move through a bounded list with Page Up and Page Down.
    pub fn scroll(&mut self, delta: isize) {
        self.page = self.page.saturating_add_signed(delta).min(self.pages() - 1);
    }
}
