//! Fallback only for unbound USB HID interfaces. Do not reset, detach,
//! configure, claim or send an output report to a receiver. One short
//! synchronous interrupt at most per UI pass, never a retained callback.
use super::*;
use core::ptr::NonNull;
use orbita_hw::usb_hid::mouse::Motion;
use orbita_setup::pointer::hid::{self as policy, Decoder, Outcome, Schedule};
use uefi::{Identify, proto::usb::io::ControlTransfer};
use uefi_raw::protocol::usb::UsbTransferStatus;

const CONTROL_MS: u32 = 12;

fn unbound(handle: Handle) -> bool {
    let Some(st) = uefi::table::system_table_raw() else {
        return false;
    };
    // SAFETY: the setup loop runs before ExitBootServices on the BSP.
    let Some(bs) = (unsafe { st.as_ref().boot_services.as_ref() }) else {
        return false;
    };
    let mut buffer = core::ptr::null();
    let mut count = 0;
    // SAFETY: the handle is checked by firmware. Both output slots are
    // writable. The protocol GUID belongs to USB I/O, not the bus driver.
    let status = unsafe {
        (bs.open_protocol_information)(handle.as_ptr(), &UsbIo::GUID, &mut buffer, &mut count)
    };
    if status != Status::SUCCESS {
        return false;
    }
    let Some(ptr) = NonNull::new(buffer.cast_mut()) else {
        return count == 0;
    };
    let mask = OpenProtocolAttributes::ByDriver as u32
        | OpenProtocolAttributes::ByChildController as u32
        | OpenProtocolAttributes::Exclusive as u32;
    // SAFETY: successful UEFI OpenProtocolInformation returns an allocated
    // array of this exact length. Refuse excessive counts and free it once.
    let free = count <= 256
        && unsafe { core::slice::from_raw_parts(buffer, count) }
            .iter()
            .all(|item| item.attributes & mask == 0);
    // SAFETY: the array belongs to this call. No reference survives.
    let _ = unsafe { boot::free_pool(ptr.cast()) };
    free
}

fn report_size(io: &mut UsbIo, number: u8, alternate: u8) -> Option<usize> {
    // Prefer the standard configuration query. Some composite devices
    // stall EP0 on a standalone HID class-descriptor request even though
    // their configuration contains the complete report size.
    if let Some(n) = from_configuration(io, number, alternate) {
        return Some(n);
    }
    let mut header = [0; 9];
    if io
        .control_transfer(
            0x81,
            6,
            0x2100,
            u16::from(number),
            ControlTransfer::DataIn(&mut header),
            CONTROL_MS,
        )
        .is_ok()
        && let Some(n) = policy::report_size(&header)
    {
        return Some(n);
    }
    None
}

fn from_configuration(io: &mut UsbIo, number: u8, alternate: u8) -> Option<usize> {
    // Only use descriptor index zero when that configuration is active.
    let config = io.config_descriptor().ok()?;
    let count = usize::from(config.total_length);
    if !(9..=4096).contains(&count) {
        return None;
    }
    let mut bytes = alloc::vec![0; count];
    io.control_transfer(
        0x80,
        6,
        0x0200,
        0,
        ControlTransfer::DataIn(&mut bytes),
        CONTROL_MS,
    )
    .ok()?;
    if bytes[5] != config.configuration_value {
        return None;
    }
    policy::configuration_size(&bytes, number, alternate)
}

pub(super) struct Receiver {
    handle: Handle,
    pub(super) interface: Interface,
    alternate: u8,
    endpoint: u8,
    packet: usize,
    decoder: Decoder,
    schedule: Schedule,
    #[cfg(feature = "trace")]
    logged: [bool; 3],
}

impl Receiver {
    pub(super) fn open(handle: Handle, interface: Interface) -> Option<Self> {
        if !interface.candidate() || !unbound(handle) {
            trace!("hid skip interface={} owner=firmware", interface.number);
            return None;
        }
        // SAFETY: one synchronous descriptor query, never an exclusive claim.
        let mut usb = unsafe { borrow::<UsbIo>(handle) }?;
        let io = usb.get_mut()?;
        let descriptor = io.interface_descriptor().ok()?;
        if super::identity(io, descriptor)? != interface || descriptor.num_endpoints > 16 {
            return None;
        }
        let mut found = None;
        for index in 0..descriptor.num_endpoints {
            let ep = io.endpoint_descriptor(index).ok()?;
            if let Some(size) =
                policy::packet(ep.endpoint_address, ep.attributes, ep.max_packet_size)
            {
                if found.is_some() {
                    return None;
                }
                found = Some((ep.endpoint_address, size));
            }
        }
        let (endpoint, packet) = found?;
        let number = interface.number;
        let alternate = descriptor.alternate_setting;
        let protocol = if interface.boot_mouse() {
            let mut byte = [0xff];
            io.control_transfer(
                0xa1,
                3,
                0,
                u16::from(number),
                ControlTransfer::DataIn(&mut byte),
                CONTROL_MS,
            )
            .ok()?;
            Some(byte[0])
        } else {
            None
        };
        let mut bytes = Vec::new();
        if protocol != Some(0) {
            let Some(size) = report_size(io, number, alternate) else {
                trace!("hid skip interface={number} missing report size");
                return None;
            };
            bytes.resize(size, 0);
            io.control_transfer(
                0x81,
                6,
                0x2200,
                u16::from(number),
                ControlTransfer::DataIn(&mut bytes),
                CONTROL_MS,
            )
            .inspect_err(|_e| trace!("hid skip interface={number} report={:?}", _e.status()))
            .ok()?;
        }
        let Some(decoder) = Decoder::new(interface, protocol, &bytes, packet) else {
            trace!("hid skip interface={number} no relative mouse layout");
            return None;
        };
        Some(Self {
            handle,
            interface,
            alternate,
            endpoint,
            packet,
            decoder,
            schedule: Schedule::default(),
            #[cfg(feature = "trace")]
            logged: [false; 3],
        })
    }

    pub(super) fn ready(&self, now: u64) -> bool {
        self.schedule.ready(now)
    }

    fn transfer(&mut self) -> core::result::Result<Option<Motion>, Status> {
        if !unbound(self.handle) {
            return Err(Status::ACCESS_DENIED);
        }
        // SAFETY: reopen for each request and validate the interface identity
        // before issuing an interrupt transfer. No borrowed handle survives.
        let mut usb = unsafe { borrow::<UsbIo>(self.handle) }.ok_or(Status::NOT_FOUND)?;
        let io = usb.get_mut().ok_or(Status::NOT_FOUND)?;
        let descriptor = io.interface_descriptor().map_err(|e| e.status())?;
        if descriptor.alternate_setting != self.alternate
            || super::identity(io, descriptor) != Some(self.interface)
        {
            return Err(Status::MEDIA_CHANGED);
        }
        let mut data = [0; 1024];
        // A full-speed composite receiver may only be scheduled at the
        // next 1 ms USB frame. A 1 ms timeout can consume the packet but
        // cancel before completion is reported. Keep one call per pass.
        let timeout = if self.interface.boot_mouse() { 2 } else { 3 };
        match io.sync_interrupt_receive(self.endpoint, &mut data[..self.packet], timeout) {
            Ok(n) if n <= self.packet => Ok(self.decoder.motion(&data[..n])),
            Ok(_) => Err(Status::BAD_BUFFER_SIZE),
            Err(e)
                if e.status() == Status::TIMEOUT
                    || e.status() == Status::NOT_READY
                    || e.data()
                        .intersects(UsbTransferStatus::NAK | UsbTransferStatus::TIMEOUT) =>
            {
                Ok(None)
            }
            Err(e) => Err(e.status()),
        }
    }

    /// Err means drop this source and cancel any drag without activation.
    pub(super) fn sample(
        &mut self,
        clock: &Clock,
        cursor: &mut Cursor,
        source: usize,
    ) -> core::result::Result<Option<Point>, ()> {
        let start = clock.now();
        let result = self.transfer();
        let end = clock.now();
        let outcome = match result {
            Ok(Some(_)) => Outcome::Received,
            Ok(None) => Outcome::Idle,
            Err(_) => Outcome::Error,
        };
        #[cfg(feature = "trace")]
        if !core::mem::replace(&mut self.logged[outcome as usize], true) {
            let state = match result {
                Ok(Some(_)) => Status::SUCCESS,
                Ok(None) => Status::NOT_READY,
                Err(error) => error,
            };
            trace!("hid poll={state:?} us={}", end.saturating_sub(start));
        }
        if !self.schedule.finish(start, end, outcome)
            || matches!(
                result,
                Err(Status::NOT_FOUND | Status::ACCESS_DENIED | Status::MEDIA_CHANGED)
            )
        {
            trace!(
                "hid stop us={} status={:?}",
                end.saturating_sub(start),
                result.err()
            );
            return Err(());
        }
        Ok(result.ok().flatten().and_then(|movement| {
            let delta = [movement.dx, movement.dy, movement.wheel].map(i32::from);
            cursor.relative(source, delta, [8, 8, 1], movement.buttons & 1 != 0)
        }))
    }
}
