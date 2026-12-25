//! Direct-boot single-vCPU backend for Windows Hypervisor Platform.
//!
//! The partition has only two private GPA ranges. Every guest port is
//! dispatched to the shared Orbita device model, with the processor stopped.
//! No firmware, host device, or secondary VM process is involved.

mod abi;
mod api;
mod ram;

#[cfg(test)]
mod tests;

use super::{Error, GDT, GDT_LIMIT, PML4};
use abi::{Exit, Registers, Value};
use api::{Api, Handle, check};
use orbita_proto::vm::{IMAGE_BASE, IMAGE_LIMIT, RAM_END};
use ram::Ram;
use std::{
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, AtomicI32, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
use super::{Devices, Image};

const CPU: u32 = 0;
const KICK: Duration = Duration::from_millis(50);

/// Check the system hypervisor and create a real one-processor partition
/// before opening a guest drive or starting any guest code.
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub(super) fn available() -> Result<(), Error> {
    let api = Api::load()?;
    Partition::new(&api)?.close()
}

/// Start at the validated PE export, in ring zero and 64-bit paging mode.
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub(super) fn run(image: &Image, devices: &mut Devices) -> Result<(), Error> {
    let api = Api::load()?;
    let mut partition = Partition::new(&api)?;
    let mut low = Ram::allocate(RAM_END)?;
    let mut high = Ram::allocate(IMAGE_LIMIT)?;
    image.prepare_hardware(devices, low.bytes(), high.bytes())?;
    partition.boot(image.entry, low, high)?;
    let outcome = partition.run(devices, KICK);
    outcome.and(partition.close())
}

trait Bus {
    fn active(&mut self) -> Result<bool, Error>;
    fn read_port(&mut self, port: u16, size: usize) -> u32;
    fn write_port(
        &mut self,
        port: u16,
        size: usize,
        data: u32,
        low: &mut [u8],
    ) -> Result<(), Error>;
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
impl Bus for Devices {
    fn active(&mut self) -> Result<bool, Error> {
        self.check_timeout()?;
        Ok(!self.exited)
    }

    fn read_port(&mut self, port: u16, size: usize) -> u32 {
        self.input(port, size)
    }

    fn write_port(
        &mut self,
        port: u16,
        size: usize,
        data: u32,
        low: &mut [u8],
    ) -> Result<(), Error> {
        self.output(port, size, data, low)
    }
}

struct Mapping {
    guest: u64,
    memory: Ram,
}

struct Partition<'a> {
    api: &'a Api,
    handle: Handle,
    has_cpu: bool,
    ram: [Option<Mapping>; 2],
}

impl<'a> Partition<'a> {
    fn new(api: &'a Api) -> Result<Self, Error> {
        api.require_hypervisor()?;
        let mut handle = null_mut();
        // SAFETY: live DLL and writable storage for one partition handle.
        check("WHvCreatePartition", unsafe { (api.create)(&mut handle) })?;
        if handle.is_null() {
            return Err("WHvCreatePartition returned a null handle".into());
        }
        // Install the owner before the first fallible configuration step.
        let mut owner = Self {
            api,
            handle,
            has_cpu: false,
            ram: [None, None],
        };
        let count = 1_u32;
        // SAFETY: the new partition accepts one UINT32 processor-count property.
        check("WHvSetPartitionProperty(ProcessorCount)", unsafe {
            (api.set)(handle, abi::COUNT_PROPERTY, &count, size_of::<u32>() as u32)
        })?;
        // SAFETY: the required property has been set; no prior setup.
        check("WHvSetupPartition", unsafe { (api.setup)(handle) })?;
        // SAFETY: VP 0 is the sole processor and flags are reserved (zero).
        check("WHvCreateVirtualProcessor", unsafe {
            (api.create_vp)(handle, CPU, 0)
        })?;
        owner.has_cpu = true;
        Ok(owner)
    }

    fn boot(&mut self, entry: u64, low: Ram, high: Ram) -> Result<(), Error> {
        let registers = abi::boot_registers(entry)?;
        if self.ram.iter().any(Option::is_some) {
            return Err("WHP memory already configured".into());
        }
        for (slot, guest, memory, permissions) in [
            (0, 0, low, abi::READ_WRITE),
            (1, IMAGE_BASE, high, abi::READ_WRITE | abi::EXECUTE),
        ] {
            // SAFETY: private contiguous committed pages, aligned host/GPA
            // bases and lengths. Ownership moves into the partition on success.
            check("WHvMapGpaRange", unsafe {
                (self.api.map)(
                    self.handle,
                    memory.pointer(),
                    guest,
                    memory.size as u64,
                    permissions,
                )
            })?;
            self.ram[slot] = Some(Mapping { guest, memory });
        }
        set_registers(self.api, self.handle, &registers.names, &registers.values)
    }

    fn run(&mut self, bus: &mut impl Bus, period: Duration) -> Result<(), Error> {
        if self.ram[1].is_none() {
            return Err("WHP processor has no kernel image".into());
        }
        let low = &mut self.ram[0]
            .as_mut()
            .ok_or("WHP processor has no RAM")?
            .memory;
        let api = self.api;
        let handle = self.handle;
        let interrupt = Interrupt {
            handle: &self.handle,
            call: api.cancel,
        };
        let in_guest = AtomicBool::new(false);
        let failure = AtomicI32::new(0);
        thread::scope(|scope| {
            let (stop, wait) = mpsc::channel::<()>();
            let armed = &in_guest;
            let status = &failure;
            let watchdog = thread::Builder::new()
                .name("orbita-whp-tick".into())
                .spawn_scoped(scope, move || {
                    while let Err(RecvTimeoutError::Timeout) = wait.recv_timeout(period) {
                        if armed.load(Ordering::Acquire) {
                            let hr = interrupt.cancel();
                            if hr != 0 {
                                // Keep trying to interrupt a still-running guest.
                                status.store(hr, Ordering::Release);
                            }
                        }
                    }
                })?;
            let outcome = run_loop(api, handle, low, bus, &in_guest, &failure);
            // Closing the channel also wakes the thread on panic/unwind.
            drop(stop);
            watchdog.join().map_err(|_| "WHP timer thread failed")?;
            outcome.and(check(
                "WHvCancelRunVirtualProcessor",
                failure.load(Ordering::Acquire),
            ))
        })
    }

    fn close(mut self) -> Result<(), Error> {
        self.release()
    }

    fn release(&mut self) -> Result<(), Error> {
        let handle = std::mem::replace(&mut self.handle, null_mut());
        if handle.is_null() {
            return Ok(());
        }
        let mut result = Ok(());
        if self.has_cpu {
            // SAFETY: no run is active. The scoped cancellation thread has
            // joined and cannot issue a late call against this handle.
            result = check("WHvDeleteVirtualProcessor", unsafe {
                (self.api.delete_vp)(handle, CPU)
            });
        }
        for slot in self.ram.iter_mut().rev() {
            if let Some(mapping) = slot {
                // SAFETY: exactly the address and size that previously mapped.
                let status =
                    unsafe { (self.api.unmap)(handle, mapping.guest, mapping.memory.size as u64) };
                if status == 0 {
                    *slot = None;
                } else {
                    result = result.and(check("WHvUnmapGpaRange", status));
                }
            }
        }
        // SAFETY: last call for this partition, also after partial setup.
        let deleted = unsafe { (self.api.delete)(handle) };
        if deleted != 0 {
            // If both removal paths fail, keep any still-mapped pages reserved
            // until process exit. Reusing them would leave a dangling mapping.
            for slot in self.ram.iter_mut().filter_map(Option::take) {
                std::mem::forget(slot);
            }
        }
        result.and(check("WHvDeletePartition", deleted))
    }
}

impl Drop for Partition<'_> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// The timer only gets the cancellation export, not the RAM or devices.
struct Interrupt<'a> {
    handle: &'a Handle,
    call: api::Cancel,
}

// SAFETY: WHvCancelRunVirtualProcessor is expressly callable from another
// thread. The handle is borrowed until the scope joins; no API or partition
// teardown can overlap that scope.
unsafe impl Send for Interrupt<'_> {}

impl Interrupt<'_> {
    fn cancel(&self) -> i32 {
        // SAFETY: live partition and VP 0, reserved flags are zero.
        unsafe { (self.call)(*self.handle, CPU, 0) }
    }
}

fn set_registers(api: &Api, handle: Handle, names: &[u32], values: &[Value]) -> Result<(), Error> {
    debug_assert_eq!(names.len(), values.len());
    // SAFETY: equal-length contiguous arrays of SDK names and aligned
    // WHV_REGISTER_VALUEs. VP 0 exists and is currently stopped.
    check("WHvSetVirtualProcessorRegisters", unsafe {
        (api.write)(
            handle,
            CPU,
            names.as_ptr(),
            names.len() as u32,
            values.as_ptr(),
        )
    })
}

fn run_loop(
    api: &Api,
    handle: Handle,
    low: &mut Ram,
    bus: &mut impl Bus,
    armed: &AtomicBool,
    failure: &AtomicI32,
) -> Result<(), Error> {
    while bus.active()? {
        let mut exit = Exit::default();
        armed.store(true, Ordering::Release);
        // SAFETY: exactly one VP is running. There is no outstanding slice
        // of either mapping. The exit buffer has the SDK size and alignment.
        let hr = unsafe { (api.run)(handle, CPU, &mut exit, size_of::<Exit>() as u32) };
        armed.store(false, Ordering::Release);
        check("WHvRunVirtualProcessor", hr)?;
        check(
            "WHvCancelRunVirtualProcessor",
            failure.load(Ordering::Acquire),
        )?;
        if !bus.active()? {
            break;
        }
        let Some(io) = exit.decode()? else {
            continue;
        };
        let mut updates = Registers {
            names: [abi::RIP, abi::RAX],
            values: [Value::scalar(io.next_rip), Value::scalar(0)],
        };
        let count = if let Some(value) = io.output {
            bus.write_port(io.port, io.size, value, low.bytes())?;
            1
        } else {
            updates.values[1] = Value::scalar(io.input_rax(bus.read_port(io.port, io.size)));
            2
        };
        if !bus.active()? {
            break;
        }
        set_registers(
            api,
            handle,
            &updates.names[..count],
            &updates.values[..count],
        )?;
    }
    Ok(())
}
