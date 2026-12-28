//! Named, single-session virtual BLE mouse input for the desktop test kit.
//! Never touches a UART, a USB radio, or the Nearby file-transfer protocol.
use alloc::rc::Rc;
use core::cell::RefCell;
use orbita_hw::bluetooth::lab::{Status, VirtualMouse};
use orbita_hw::virtio_serial::{Port, Serial, Service};

#[derive(Default, Clone)]
pub(in crate::gui) struct Pointer(Rc<RefCell<Option<VirtualMouse>>>);

impl Pointer {
    /// The GUI and controller poll on the same thread. Read at most one
    /// transition per frame, without clearing a real mouse's held buttons.
    pub(in crate::gui) fn combine(
        &self,
        mut input: crate::usb::Input,
    ) -> (crate::usb::Input, bool) {
        let Some(motion) = self.0.borrow_mut().as_mut().and_then(VirtualMouse::sample) else {
            return (input, false);
        };
        if motion.buttons & 1 != 0 {
            input.pen_pressure = None;
        }
        input.buttons |= motion.buttons;
        input.dx = input.dx.saturating_add(i32::from(motion.dx));
        input.dy = input.dy.saturating_add(i32::from(motion.dy));
        input.wheel = input.wheel.saturating_add(i32::from(motion.wheel));
        input.mice = input.mice.saturating_add(1);
        (input, true)
    }
}

#[derive(Default)]
pub(super) struct Lab {
    port: Option<Port>,
    pub(super) last: Option<Status>,
    pub(super) pointer: Pointer,
}

impl Lab {
    pub(super) fn poll(&mut self, bus: &mut Serial, ms: u64) {
        let current = bus.port(Service::BluetoothLab);
        if self.port != current {
            // A port generation change invalidates all partial H4 data,
            // queued notifications and held buttons before the next frame.
            self.port = current;
            self.last = None;
            *self.pointer.0.borrow_mut() = current.map(|_| VirtualMouse::new(ms));
            orbita_std::println!("Orbita OS: virtual H4 mouse attached={}", current.is_some());
        }
        let Some(port) = current else {
            return;
        };
        let mut binding = self.pointer.0.borrow_mut();
        let Some(mouse) = binding.as_mut() else {
            return;
        };
        bus.read(port, |fragment| mouse.receive(ms, fragment));
        mouse.poll(ms, |request| bus.try_send(port, request));
        let status = mouse.status();
        if self.last != Some(status) {
            self.last = Some(status);
            orbita_std::println!("Orbita OS: virtual H4 mouse {status:?}");
        }
    }
}
