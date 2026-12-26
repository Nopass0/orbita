//! Snapshot only. A displayed adapter isn't permission to send a command.

/// Current controller and test mouse, observed independently.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Default)]
pub struct Summary {
    /// Attached USB controllers, if the kernel can inspect them.
    pub usb: Option<Controller>,
    /// Mouse state for the explicitly selected VM lab profile.
    pub virtual_mouse: Option<Mouse>,
}

/// State of the read-only capability query for the current attachment.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Controller {
    /// USB interface recognized, waiting for permission.
    Available,
    /// A user authorized both local information commands.
    Reading,
    /// Both controller replies passed validation.
    Complete {
        /// Local supported features advertise LE controller support.
        le: bool,
    },
    /// Detailed rejection available in Devices.
    Failed,
    /// Number of candidates requiring individual inspection.
    Multiple(u16),
}

/// Session state for a virtual mouse on the dedicated H4 test port.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Mouse {
    /// Waiting for controller initialization.
    Starting,
    /// Filtering simulated LE advertisements.
    Scanning,
    /// Establishing the simulated link.
    Connecting,
    /// Reading HID characteristics and subscribing to input.
    Discovering,
    /// Notification channel active.
    Ready,
    /// Disconnected or rejected. Input disabled.
    Closed,
}

impl Summary {
    /// Whether Settings needs two separate status rows.
    pub fn both(&self) -> bool {
        self.usb.is_some() && self.virtual_mouse.is_some()
    }
}
