//! Linux/x86-64 KVM capability detection and native execution of a fixed guest.

use kvm_bindings::{KVM_API_VERSION, kvm_regs, kvm_userspace_memory_region};
use kvm_ioctls::{Cap, Kvm, VcpuExit};
use std::{cell::UnsafeCell, io};

const PAGE_SIZE: usize = 4096;
const GUEST_ENTRY: u64 = 0x1000;
const PORT: u8 = 0xe9;
const VALUE: u8 = 0x2a;
const GUEST_CODE: [u8; 5] = [
    0xb0, VALUE, // mov al, VALUE
    0xe6, PORT, // out PORT, al
    0xf4, // hlt
];

#[repr(align(4096))]
struct GuestPage([u8; PAGE_SIZE]);

// Keep the operation name next to errors from the native API.
fn step<T, E: std::fmt::Display>(operation: &str, result: Result<T, E>) -> Result<T, String> {
    result.map_err(|error| format!("{operation}: {error}"))
}

fn checked_device() -> Result<(Kvm, usize), String> {
    let kvm = step("open /dev/kvm", Kvm::new())?;
    let api = kvm.get_api_version();
    if api < 0 {
        return Err(format!(
            "KVM_GET_API_VERSION: {}",
            io::Error::last_os_error()
        ));
    }
    if api != KVM_API_VERSION as i32 {
        return Err(format!("KVM API version {api}, expected {KVM_API_VERSION}"));
    }
    let user_memory = kvm.check_extension_int(Cap::UserMemory);
    if user_memory < 0 {
        return Err(format!(
            "KVM_CHECK_EXTENSION: {}",
            io::Error::last_os_error()
        ));
    }
    if user_memory == 0 {
        return Err("KVM userspace memory slots unavailable".into());
    }
    let run_bytes = step("KVM_GET_VCPU_MMAP_SIZE", kvm.get_vcpu_mmap_size())?;
    Ok((kvm, run_bytes))
}

pub(super) fn probe() -> Result<String, String> {
    let (_, run_bytes) = checked_device()?;
    Ok(format!(
        "API {KVM_API_VERSION}, userspace memory supported, vCPU run mapping {run_bytes} B"
    ))
}

pub(super) fn smoke() -> Result<(), String> {
    let (kvm, _) = checked_device()?;
    // Declare the allocation first so the vCPU and VM close before KVM's
    // backing memory is freed on both success and error paths.
    let mut page = GuestPage([0; PAGE_SIZE]);
    page.0[..GUEST_CODE.len()].copy_from_slice(&GUEST_CODE);
    let page = Box::new(UnsafeCell::new(page));
    let vm = step("create VM", kvm.create_vm())?;
    if kvm.check_extension(Cap::SetIdentityMapAddr) {
        step(
            "set guest identity-map address",
            vm.set_identity_map_address(0xfffb_c000),
        )?;
    }
    if kvm.check_extension(Cap::SetTssAddr) {
        step("set guest TSS address", vm.set_tss_address(0xfffb_d000))?;
    }

    let region = kvm_userspace_memory_region {
        slot: 0,
        flags: 0,
        guest_phys_addr: GUEST_ENTRY,
        memory_size: PAGE_SIZE as u64,
        userspace_addr: page.get() as u64,
    };
    // SAFETY: The page is aligned and fully initialized. Its stable allocation
    // outlives the VM and no Rust references access it while registered.
    step("register guest page", unsafe {
        vm.set_user_memory_region(region)
    })?;

    let mut vcpu = step("create vCPU", vm.create_vcpu(0))?;
    let mut sregs = step("read vCPU special registers", vcpu.get_sregs())?;
    sregs.cs.base = 0;
    sregs.cs.selector = 0;
    step("set vCPU special registers", vcpu.set_sregs(&sregs))?;
    let regs = kvm_regs {
        rip: GUEST_ENTRY,
        rflags: 2,
        ..Default::default()
    };
    step("set vCPU registers", vcpu.set_regs(&regs))?;

    check_output(step("run vCPU to guest port output", vcpu.run())?)?;
    match step("run vCPU to guest halt", vcpu.run())? {
        VcpuExit::Hlt => Ok(()),
        other => Err(format!("expected guest halt, received {other:?}")),
    }
}

fn check_output(exit: VcpuExit<'_>) -> Result<(), String> {
    match exit {
        VcpuExit::IoOut(port, [VALUE]) if port == u16::from(PORT) => Ok(()),
        other => Err(format!(
            "expected output byte {VALUE:#04x} on port {PORT:#04x}, received {other:?}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_port_value_and_payload_width() {
        assert!(check_output(VcpuExit::IoOut(u16::from(PORT), &[VALUE])).is_ok());
        assert!(check_output(VcpuExit::IoOut(0, &[VALUE])).is_err());
        assert!(check_output(VcpuExit::IoOut(u16::from(PORT), &[0])).is_err());
        assert!(check_output(VcpuExit::IoOut(u16::from(PORT), &[VALUE, 0])).is_err());
        assert!(check_output(VcpuExit::Hlt).is_err());
    }

    #[test]
    #[ignore = "requires writable /dev/kvm on Linux x86-64"]
    fn native_guest_emits_byte_and_halts() {
        smoke().unwrap();
    }
}
