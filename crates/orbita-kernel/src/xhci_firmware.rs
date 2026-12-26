//! Read-only firmware PCI I/O before ExitBootServices. Desktop and Live size the
//! low DMA reservation. The optional diagnostic targets QEMU only.
use core::{ffi::c_void, ptr::{self, NonNull}};
use orbita_hw::bar_resource::{assigned_memory_length, QWORD_HEADER, SINGLE_RESOURCE_BYTES};
#[cfg(all(feature = "xhci-firmware-probe", not(feature = "live-usb")))]
use orbita_hw::{bar_resource::{is_qemu_xhci_endpoint, legacy_address}, xhci_layout, xhci_observation::Observation, PciAddress};
use r_efi::protocols::pci_io as raw;
use uefi::{Identify, boot::{self, OpenProtocolAttributes, OpenProtocolParams, SearchType}, proto::unsafe_protocol};

#[repr(transparent)]
#[unsafe_protocol("4cf5b200-68b8-4ca5-9eec-b23e3f50029a")]
struct PciIo(raw::Protocol);

/// Inspect at most one QEMU xHCI function while firmware still owns the bus.
/// Any absent or unsupported observation leaves the device untouched.
#[cfg(all(feature = "xhci-firmware-probe", not(feature = "live-usb")))]
pub(crate) fn probe_qemu_xhci() -> Option<Observation> {
    let Ok(handles) = boot::locate_handle_buffer(SearchType::ByProtocol(&PciIo::GUID)) else {
        orbita_platform::log_line("xhci firmware probe: PCI I/O unavailable");
        return None;
    };
    for &handle in handles.iter().take(256) {
        let opts = OpenProtocolParams { handle, agent: boot::image_handle(), controller: None };
        // SAFETY: no driver connect, disconnect or protocol modifications
        // occur while this reference is scoped, before exit boot services.
        let Ok(mut scoped) = (unsafe { boot::open_protocol::<PciIo>(opts, OpenProtocolAttributes::GetProtocol) }) else { continue; };
        let p = &mut scoped.0;
        let Some(config) = config(p) else { continue; };
        if !is_qemu_xhci_endpoint(config) {
            continue;
        }
        if config[1] & 2 == 0 {
            orbita_platform::log_line("xhci firmware probe: memory decoding disabled");
            return None;
        }
        let Some(address) = location(p) else {
            orbita_platform::log_line("xhci firmware probe: PCI location unavailable");
            return None;
        };
        return report(p, address);
    }
    orbita_platform::log_line("xhci firmware probe: no QEMU xHCI controller");
    None
}

/// Read identity, command, class and header type from conventional config space.
fn config(p: &mut raw::Protocol) -> Option<[u32; 4]> {
    let mut values = [0u32; 4];
    let read = p.pci.read;
    let ok = !read(p, raw::WIDTH_UINT32, 0, values.len(), values.as_mut_ptr().cast()).is_error();
    ok.then_some(values)
}

/// Resolve the read-only firmware location; refuse partial/invalid metadata.
#[cfg(all(feature = "xhci-firmware-probe", not(feature = "live-usb")))]
fn location(p: &mut raw::Protocol) -> Option<PciAddress> {
    let (mut segment, mut bus, mut device, mut function) = (usize::MAX, usize::MAX, usize::MAX, usize::MAX);
    let get = p.get_location;
    if get(p, &mut segment, &mut bus, &mut device, &mut function).is_error() {
        return None;
    }
    legacy_address(segment, bus, device, function)
}

/// Copy one firmware-owned descriptor and free its allocation before exit.
fn resource_length(p: &mut raw::Protocol) -> Option<usize> {
    let mut resources = ptr::null_mut::<c_void>();
    let get = p.get_bar_attributes;
    if get(p, 0, ptr::null_mut(), &mut resources).is_error() {
        return None;
    }
    let ptr = NonNull::new(resources.cast::<u8>())?;
    // SAFETY: on success the firmware returns an allocated list starting
    // with at least a two-byte end tag, or a full QWORD descriptor. Read
    // byte zero first: an end-only list must not be read as a QWORD.
    let len = unsafe {
        let start = ptr.as_ptr();
        if start.read() != QWORD_HEADER[0] || start.add(1).read() != QWORD_HEADER[1]
            || start.add(2).read() != QWORD_HEADER[2]
        {
            None
        } else {
            // The recognized QWORD descriptor (46 B) must be followed by at
            // least a valid next descriptor/end tag. We accept only one BAR.
            assigned_memory_length(core::slice::from_raw_parts(start, SINGLE_RESOURCE_BYTES))
        }
    };
    // SAFETY: the firmware allocated the descriptor with AllocatePool and
    // we retain no reference or pointer into it after this call.
    unsafe { boot::free_pool(ptr) }.ok()?;
    len
}

/// Use firmware PCI I/O for one fixed read; never set decode bits or BARs.
#[cfg(all(feature = "xhci-firmware-probe", not(feature = "live-usb")))]
fn report(p: &mut raw::Protocol, address: PciAddress) -> Option<Observation> {
    let mut bar = [0u32; 2];
    let read_config = p.pci.read;
    if read_config(p, raw::WIDTH_UINT32, 0x10, bar.len(), bar.as_mut_ptr().cast()).is_error() {
        orbita_platform::log_line("xhci firmware probe: BAR0 config read refused");
        return None;
    }
    if bar[0] & 7 != 4 {
        orbita_platform::log_line("xhci firmware probe: BAR0 is not 64-bit memory");
        return None;
    }
    let Some(length) = resource_length(p)
        .filter(|&len| len >= xhci_layout::XHCI_CAP_PREFIX_LEN && len.is_power_of_two())
    else {
        orbita_platform::log_line("xhci firmware probe: BAR0 resource unavailable");
        return None;
    };
    let mut words = [0u32; xhci_layout::XHCI_CAP_PREFIX_LEN / 4];
    let read = p.mem.read;
    if read(p, raw::WIDTH_UINT32, 0, 0, words.len(), words.as_mut_ptr().cast()).is_error() {
        orbita_platform::log_line("xhci firmware probe: BAR0 read refused");
        return None;
    }
    let mut bytes = [0; xhci_layout::XHCI_CAP_PREFIX_LEN];
    for (dst, word) in bytes.chunks_exact_mut(4).zip(words) {
        dst.copy_from_slice(&word.to_le_bytes());
    }
    let Some(observation) = Observation::new(address, bar[0], bar[1], length, &bytes) else {
        orbita_platform::log_line("xhci firmware probe: BAR0 metadata or layout rejected");
        return None;
    };
    let layout = observation.layout();
    orbita_platform::log_line_fmt(format_args!(
        "xhci firmware probe: 1b36:000d BAR0={} version={:04x} slots={} interrupters={} ports={} bdf={:04x}:{:02x}:{:02x}.{}",
        length, layout.version, layout.slots, layout.interrupters, layout.ports,
        address.segment, address.bus, address.device, address.function));
    Some(observation)
}

/// Size a bounded reservation from xHCI capability registers via UEFI's PCI I/O
/// protocol. Only the controller class is inspected beyond the PCI header.
/// No BAR sizing writes, controller ownership changes or retained EFI handles.
pub(crate) fn dma32_pages(force_32: bool) -> usize {
    use orbita_hw::xhci::dma32::{MAX_PAGES, reserve_pages};
    let Ok(handles) = boot::locate_handle_buffer(SearchType::ByProtocol(&PciIo::GUID)) else {
        return 0;
    };
    let mut total = 0;
    for &handle in handles.iter() {
        let opts = OpenProtocolParams {
            handle,
            agent: boot::image_handle(),
            controller: None,
        };
        // SAFETY: synchronous read-only PCI I/O on the BSP before EBS. This
        // protocol is closed before the next iteration or memory reservation.
        let Ok(mut scoped) =
            (unsafe { boot::open_protocol::<PciIo>(opts, OpenProtocolAttributes::GetProtocol) })
        else {
            continue;
        };
        let p = &mut scoped.0;
        let Some(header) = config(p) else { continue };
        if header[2] >> 8 != 0x0c0330 || (header[3] >> 16) & 0x7f != 0 {
            continue;
        }
        let mut values = [0u32; 3]; // HCSPARAMS2, HCSPARAMS3, HCCPARAMS1
        let read = p.mem.read;
        let valid = header[1] & 2 != 0
            && resource_length(p).is_some_and(|len| len >= 0x14)
            && !read(
                p,
                raw::WIDTH_UINT32,
                0,
                8,
                values.len(),
                values.as_mut_ptr().cast(),
            )
            .is_error();
        total += reserve_pages(
            valid.then_some(values[2]),
            valid.then_some(values[0]),
            force_32,
        );
        if total >= MAX_PAGES {
            return MAX_PAGES;
        }
    }
    total
}
