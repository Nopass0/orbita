//! UEFI display identity. Read the panel attached to this GOP before
//! switching modes or leaving boot services. No alloc or stored handles.
use crate::edid;
use uefi::{
    Handle, Identify,
    boot::{self, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol, SearchType},
    proto::{
        ProtocolPointer, console::gop::GraphicsOutput, device_path::DevicePath, unsafe_protocol,
    },
};

/// Ephemeral handoff from the setup menu. The demo validates the active
/// framebuffer and available heap before accepting the user's choice.
pub const KEEP_MODE: &uefi::CStr16 = uefi::cstr16!("orbita.setup.keep-display.v1");

/// Bounded copy of an EFI EDID protocol, usable after ExitBootServices.
/// The first four blocks cover the base, CTA and DisplayID on most panels.
#[derive(Clone, Copy)]
pub struct Panel {
    len: u16,
    data: [u8; 512],
}

impl Panel {
    /// A GOP with no associated, readable EDID.
    pub const UNKNOWN: Self = Self {
        len: 0,
        data: [0; 512],
    };

    /// EDID blocks, including at least a checksum-validated base block.
    pub fn bytes(&self) -> Option<&[u8]> {
        (self.len != 0).then_some(&self.data[..self.len as usize])
    }

    /// Prefer a detailed DisplayID timing for screens wider than 4095 pixels.
    pub fn preferred(&self) -> Option<(usize, usize)> {
        self.bytes().and_then(edid::preferred_size)
    }
}

#[repr(C)]
#[unsafe_protocol("bd8c1056-9f36-44ec-92a8-a6337f817986")]
struct Active {
    size: u32,
    edid: *const u8,
}

#[repr(C)]
#[unsafe_protocol("1c0c34f6-d380-41fa-a049-8ad06c1a66aa")]
struct Discovered {
    size: u32,
    edid: *const u8,
}

fn read<P: ProtocolPointer + ?Sized, T>(
    handle: Handle,
    f: impl FnOnce(&P) -> Option<T>,
) -> Option<T> {
    let params = OpenProtocolParams {
        handle,
        agent: boot::image_handle(),
        controller: None,
    };
    // SAFETY: only called for immutable protocol data, copied while the
    // handle is open. No reference or protocol pointer escapes the closure.
    let protocol: ScopedProtocol<P> =
        unsafe { boot::open_protocol(params, OpenProtocolAttributes::GetProtocol) }.ok()?;
    f(protocol.get()?)
}

fn copy(size: u32, ptr: *const u8) -> Option<Panel> {
    let mut panel = Panel::UNKNOWN;
    let len = (size as usize).min(panel.data.len()) & !127;
    if ptr.is_null() || len < 128 || (ptr as usize).checked_add(len)? > 1 << 47 {
        return None;
    }
    // SAFETY: EFI_EDID_{ACTIVE,DISCOVERED}_PROTOCOL provides SizeOfEdid
    // readable bytes. Its owner is held open throughout this bounded copy.
    unsafe {
        core::ptr::copy_nonoverlapping(ptr, panel.data.as_mut_ptr(), len);
    }
    edid::parse(&panel.data[..len])?;
    panel.len = len as u16;
    Some(panel)
}

fn direct(handle: Handle) -> Option<Panel> {
    read::<Active, _>(handle, |p| copy(p.size, p.edid))
        .or_else(|| read::<Discovered, _>(handle, |p| copy(p.size, p.edid)))
}

fn child<P: ProtocolPointer>(gop: Handle, single: bool) -> Option<Panel> {
    let handles = boot::locate_handle_buffer(SearchType::ByProtocol(&P::GUID)).ok()?;
    let mut found = None;
    for &handle in handles.iter().take(32) {
        if handle == gop {
            continue;
        }
        let matches = (single && handles.len() == 1)
            || read::<DevicePath, _>(gop, |parent| {
                let bytes = parent.as_bytes();
                let prefix = bytes.get(..bytes.len().checked_sub(4)?)?;
                if prefix.is_empty() {
                    return None;
                }
                read::<DevicePath, _>(handle, |path| Some(path.as_bytes().starts_with(prefix)))
            })
            .unwrap_or(false);
        if matches && let Some(panel) = direct(handle) {
            if found.is_some() {
                return None;
            } // ambiguous connector
            found = Some(panel);
        }
    }
    found
}

/// Look up an EDID on this exact GOP or its single matching display child.
/// Never reuse the first unrelated display's timing across independent cards.
pub fn identify(gop: Handle) -> Panel {
    if let Some(panel) = direct(gop) {
        return panel;
    }
    let single = boot::locate_handle_buffer(SearchType::ByProtocol(&GraphicsOutput::GUID))
        .is_ok_and(|h| h.len() == 1);
    child::<Active>(gop, single)
        .or_else(|| child::<Discovered>(gop, single))
        .unwrap_or(Panel::UNKNOWN)
}

/// Order GOP handles for the first visible screen. Prefer the real
/// firmware console, then a monitor with EDID, then a device path over
/// a pathless console splitter. The caller still checks pixel format.
pub fn priority(handle: Handle) -> (bool, bool, bool) {
    // SAFETY: boot services are active and no system table is retained.
    let console = uefi::table::system_table_raw()
        .is_some_and(|p| unsafe { p.as_ref().stdout_handle == handle.as_ptr() });
    let physical = read::<DevicePath, _>(handle, |p| Some(p.as_bytes().len() > 4)).unwrap_or(false);
    let connected = direct(handle).is_some();
    (console && (physical || connected), connected, physical)
}
