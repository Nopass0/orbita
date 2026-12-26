//! Standalone setup runs only on the bootstrap processor while UEFI boot
//! services are active. All buffers and borrowed protocols are dropped before
//! starting another image.
use alloc::vec::Vec;
use orbita_setup::{
    Error, Result,
    install::{self, Permit, Phase},
    payload::Role,
    ui::Change,
    wizard::{Command, Item, Key, Page, Wizard},
};
use uefi::{
    Handle, Status,
    boot::{self, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol},
    proto::ProtocolPointer,
};

macro_rules! trace {
    ($($arg:tt)*)=>{{
        #[cfg(feature="trace")]
        $crate::firmware::trace(format_args!($($arg)*));
    }};
}

mod disk;
mod display;
mod images;
mod input;
mod random;
mod session;

#[global_allocator]
static HEAP: uefi::allocator::Allocator = uefi::allocator::Allocator;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    // Never reboot into a partially published target on panic.
    uefi::println!("Orbita Setup stopped. Power off before retrying.");
    loop {
        core::hint::spin_loop()
    }
}

fn bytes(size: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve_exact(size).map_err(|_| Error::Memory)?;
    data.resize(size, 0);
    Ok(data)
}

/// # Safety
/// The caller must serialize access through each returned interface. No
/// callback, controller disconnection or image handoff may run concurrently.
unsafe fn borrow<P: ProtocolPointer + ?Sized>(handle: Handle) -> Option<ScopedProtocol<P>> {
    let params = OpenProtocolParams {
        handle,
        agent: boot::image_handle(),
        controller: None,
    };
    // SAFETY: same preconditions as the caller. Never open exclusively:
    // doing that could detach a filesystem driver on another volume.
    unsafe { boot::open_protocol(params, OpenProtocolAttributes::GetProtocol) }.ok()
}

#[cfg(feature = "trace")]
fn trace(message: core::fmt::Arguments<'_>) {
    // Lab builds only. Never log text input, passwords, the challenge or GUID.
    use core::fmt::Write;
    use uefi::proto::console::serial::Serial;
    let Ok(h) = boot::get_handle_for_protocol::<Serial>() else {
        return;
    };
    // SAFETY: only this trace function accesses the firmware serial port.
    if let Some(mut serial) = unsafe { borrow::<Serial>(h) } {
        let _ = writeln!(serial, "orbita-setup: {message}\r");
    }
}

enum Leave {
    Start(Handle),
    Exit,
    Reboot,
}

#[uefi::entry]
fn main() -> Status {
    if uefi::helpers::init().is_err() {
        return Status::ABORTED;
    }
    // Reading a complete large disk can take longer than the default timeout.
    if boot::set_watchdog_timer(0, 0x1_0000, None).is_err() {
        return Status::DEVICE_ERROR;
    }
    trace!("ready");
    let mut failed = false;
    loop {
        match session::run(failed) {
            Ok(Leave::Exit) => return Status::SUCCESS,
            Ok(Leave::Reboot) => {
                uefi::runtime::reset(uefi::runtime::ResetType::COLD, Status::SUCCESS, None)
            }
            Ok(Leave::Start(image)) => {
                trace!("starting verified demo");
                if boot::start_image(image).is_ok() {
                    return Status::SUCCESS;
                }
                failed = true;
            }
            Err(error) => {
                trace!("stopped {error:?}");
                uefi::println!("Orbita Setup: {error:?}");
                return Status::ABORTED;
            }
        }
    }
}
