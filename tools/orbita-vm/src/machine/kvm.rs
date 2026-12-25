//! Linux KVM direct boot of one Orbita x86-64 vCPU.
//!
//! Only the two private RAM slots and the Orbita port model are reachable
//! by the guest. There is no passthrough, firmware or host device mapping.
//! Virtual addresses used for port payloads belong to KVM's shared run
//! page. They are unrelated to guest physical addresses in the mailbox.
use super::{Devices, Error, GDT, GDT_LIMIT, Image, PML4};
use kvm_bindings::{
    CpuId, KVM_API_VERSION, KVM_EXIT_IO, KVM_EXIT_IO_IN, KVM_EXIT_IO_OUT, KVM_MAX_CPUID_ENTRIES,
    kvm_dtable, kvm_fpu, kvm_regs, kvm_run, kvm_segment, kvm_sregs, kvm_userspace_memory_region,
};
use kvm_ioctls::{Cap, Kvm, VcpuExit, VcpuFd, VmFd};
use orbita_proto::vm::*;
use std::fs::OpenOptions;
use std::io;
use std::os::fd::{FromRawFd, IntoRawFd};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::ptr::NonNull;

mod timer;

const PAGE: usize = 4096;
const IDENTITY: u64 = 0xfffb_c000;
const TSS: usize = 0xfffb_d000;
const MAX_PACKET: usize = PAGE;

fn step<T, E: std::fmt::Display>(what: &str, result: Result<T, E>) -> Result<T, Error> {
    result.map_err(|e| format!("KVM {what}: {e}").into())
}

struct Host {
    api: Kvm,
    cpuid: CpuId,
    run_len: usize,
}

impl Host {
    fn open() -> Result<Self, Error> {
        let fd = step(
            "open /dev/kvm",
            OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
                .open("/dev/kvm"),
        )?;
        if !fd.metadata()?.file_type().is_char_device() {
            return Err("KVM: /dev/kvm is not a character device".into());
        }
        // SAFETY: transfer sole ownership of the just-opened KVM descriptor.
        let api = unsafe { Kvm::from_raw_fd(fd.into_raw_fd()) };
        let version = api.get_api_version();
        if version < 0 {
            return Err(format!("KVM_GET_API_VERSION: {}", io::Error::last_os_error()).into());
        }
        if version != KVM_API_VERSION as i32 {
            return Err(format!("KVM API {version}, expected {KVM_API_VERSION}").into());
        }
        if api.check_extension_int(Cap::UserMemory) <= 0 || api.get_nr_memslots() < 2 {
            return Err("KVM: two userspace RAM slots are required".into());
        }
        let run_len = step("get run page size", api.get_vcpu_mmap_size())?;
        if run_len < size_of::<kvm_run>() || run_len > isize::MAX as usize {
            return Err("KVM: invalid vCPU run mapping size".into());
        }
        let cpuid = step(
            "query supported CPUID",
            api.get_supported_cpuid(KVM_MAX_CPUID_ENTRIES),
        )?;
        let flags = |leaf| {
            cpuid
                .as_slice()
                .iter()
                .find(|v| v.function == leaf && v.index == 0)
                .map_or(0, |v| v.edx)
        };
        const LONG_NX: u32 = (1 << 29) | (1 << 20);
        if flags(0x8000_0001) & LONG_NX != LONG_NX || flags(1) & (1 << 26) == 0 {
            return Err("KVM: direct boot requires long mode, NX and SSE2".into());
        }
        Ok(Self {
            api,
            cpuid,
            run_len,
        })
    }

    fn create(&self) -> Result<VmFd, Error> {
        let vm = step("create VM", self.api.create_vm())?;
        // Intel's private identity-map page and three TSS pages must not
        // overlap our low RAM or the high PE image.
        if self.api.check_extension(Cap::SetIdentityMapAddr) {
            step(
                "set identity-map page",
                vm.set_identity_map_address(IDENTITY),
            )?;
        }
        if self.api.check_extension(Cap::SetTssAddr) {
            step("set TSS pages", vm.set_tss_address(TSS))?;
        }
        Ok(vm)
    }
}

/// Verify that this process can actually create a VM and a vCPU, without
/// mapping an image, executing instructions or touching the guest disk.
pub(super) fn available() -> Result<(), Error> {
    let host = Host::open()?;
    let vm = host.create()?;
    let cpu = step("create vCPU", vm.create_vcpu(0))?;
    step("configure CPUID", cpu.set_cpuid2(&host.cpuid))
}

/// Page-aligned anonymous memory. No executable host mapping is requested.
struct Ram {
    base: NonNull<u8>,
    len: usize,
}

impl Ram {
    fn allocate(bytes: u64) -> Result<Self, Error> {
        let len = usize::try_from(bytes)?;
        if len == 0 || !len.is_multiple_of(PAGE) || len > isize::MAX as usize {
            return Err("KVM: bad RAM slot size".into());
        }
        // SAFETY: no file, fixed address, executable permission or alias is
        // provided. A successful mapping contains zero-initialised bytes.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_ANONYMOUS | libc::MAP_PRIVATE,
                -1,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(format!("KVM: allocate guest RAM: {}", io::Error::last_os_error()).into());
        }
        let Some(base) = NonNull::new(ptr.cast::<u8>()) else {
            // SAFETY: a valid mapping at address zero cannot back a Rust slice.
            unsafe {
                libc::munmap(ptr, len);
            }
            return Err("KVM: null guest memory mapping".into());
        };
        Ok(Self { base, len })
    }

    fn region(&self, slot: u32, start: u64) -> Result<kvm_userspace_memory_region, Error> {
        if !start.is_multiple_of(PAGE as u64) || start.checked_add(self.len as u64).is_none() {
            return Err("KVM: bad RAM slot address".into());
        }
        Ok(kvm_userspace_memory_region {
            slot,
            flags: 0,
            guest_phys_addr: start,
            memory_size: self.len as u64,
            userspace_addr: self.base.as_ptr() as u64,
        })
    }

    /// SAFETY: no vCPU, DMA or concurrent device may touch this memory
    /// for the lifetime of the returned reference.
    unsafe fn stopped(&mut self) -> &mut [u8] {
        // SAFETY: the allocation is live and exclusive under this contract.
        unsafe { std::slice::from_raw_parts_mut(self.base.as_ptr(), self.len) }
    }
}

impl Drop for Ram {
    fn drop(&mut self) {
        // SAFETY: both VM and vCPU descriptors are destroyed before their
        // memory. This is exactly the mapping created by allocate().
        unsafe {
            libc::munmap(self.base.as_ptr().cast(), self.len);
        }
    }
}

fn registers(entry: u64, mut state: kvm_sregs) -> (kvm_sregs, kvm_regs, kvm_fpu) {
    // Match the direct-boot GDT in Image::prepare_hardware. KVM expects
    // the effective byte limit and the descriptor accessed bit.
    state.gdt = kvm_dtable {
        base: GDT,
        limit: GDT_LIMIT,
        ..Default::default()
    };
    state.idt = kvm_dtable::default();
    state.cs = kvm_segment {
        base: 0,
        limit: u32::MAX,
        selector: 8,
        type_: 11,
        present: 1,
        s: 1,
        l: 1,
        g: 1,
        ..Default::default()
    };
    let data = kvm_segment {
        base: 0,
        limit: u32::MAX,
        selector: 16,
        type_: 3,
        present: 1,
        s: 1,
        db: 1,
        g: 1,
        ..Default::default()
    };
    state.ss = data;
    state.ds = data;
    state.es = data;
    state.fs = data;
    state.gs = data;
    state.tr = kvm_segment {
        limit: 0xffff,
        type_: 11,
        present: 1,
        ..Default::default()
    };
    state.ldt = kvm_segment {
        unusable: 1,
        ..Default::default()
    };
    state.cr0 = (1 << 0) | (1 << 1) | (1 << 5) | (1 << 16) | (1 << 31); // PE MP NE WP PG
    state.cr2 = 0;
    state.cr3 = PML4;
    state.cr4 = 0x620; // PAE OSFXSR OSXMMEXCPT
    state.efer = (1 << 8) | (1 << 10) | (1 << 11); // LME LMA NXE
    let regs = kvm_regs {
        rip: entry,
        rsp: STACK_TOP - 40,
        rcx: COOKIE,
        rflags: 2,
        ..Default::default()
    };
    let fpu = kvm_fpu {
        fcw: 0x37f,
        mxcsr: 0x1f80,
        ..Default::default()
    };
    (state, regs, fpu)
}

/// kvm-ioctls exposes a byte slice for IO. Keep the direction and borrow
/// provenance of this slice until the hardware width is recovered from the
/// run header. A REP string operation is a series of *individual* accesses.
enum Payload {
    Read(*mut u8),
    Write(*const u8),
}

struct PortExit {
    port: u16,
    len: usize,
    data: Payload,
}

fn width(size: u8, count: u32, len: usize, offset: u64, run_len: usize) -> Result<usize, Error> {
    let bytes = usize::from(size);
    if !matches!(bytes, 1 | 2 | 4)
        || count == 0
        || len > MAX_PACKET
        || bytes.checked_mul(count as usize) != Some(len)
        || offset < size_of::<kvm_run>() as u64
        || !offset
            .checked_add(len as u64)
            .is_some_and(|end| end <= run_len as u64)
    {
        return Err("invalid KVM port payload".into());
    }
    Ok(bytes)
}

fn scalar(chunk: &[u8]) -> u32 {
    let mut bytes = [0; 4];
    bytes[..chunk.len()].copy_from_slice(chunk);
    u32::from_le_bytes(bytes)
}

impl PortExit {
    /// SAFETY: the pointer must be from the current VcpuExit slice. The
    /// caller cannot run or unmap this vCPU until this call has returned.
    unsafe fn dispatch(
        self,
        cpu: &mut VcpuFd,
        run_len: usize,
        devices: &mut Devices,
        low: &mut Ram,
    ) -> Result<(), Error> {
        let header = cpu.get_kvm_run();
        if header.exit_reason != KVM_EXIT_IO {
            return Err("KVM exit changed during I/O".into());
        }
        // SAFETY: KVM_EXIT_IO selects the io member. The kernel owns this
        // control record, and the vCPU is stopped for the entire dispatch.
        let io = unsafe { header.__bindgen_anon_1.io };
        let bytes = width(io.size, io.count, self.len, io.data_offset, run_len)?;
        let (dir, addr) = match self.data {
            Payload::Read(p) => (KVM_EXIT_IO_IN, p as usize),
            Payload::Write(p) => (KVM_EXIT_IO_OUT, p as usize),
        };
        if u32::from(io.direction) != dir
            || io.port != self.port
            || (header as *mut kvm_run as usize).checked_add(io.data_offset as usize) != Some(addr)
        {
            return Err("inconsistent KVM port metadata".into());
        }
        match self.data {
            Payload::Read(p) => {
                // SAFETY: this was an exclusive IO-IN slice of the same
                // length. Bounds and disjointness from the header checked above.
                let dst = unsafe { std::slice::from_raw_parts_mut(p, self.len) };
                for chunk in dst.chunks_exact_mut(bytes) {
                    chunk.copy_from_slice(&devices.input(self.port, bytes).to_le_bytes()[..bytes]);
                    if devices.exited {
                        break;
                    }
                }
            }
            Payload::Write(p) => {
                // SAFETY: use the original immutable IO-OUT slice while the
                // sole vCPU is stopped. No guest DMA is registered.
                let src = unsafe { std::slice::from_raw_parts(p, self.len) };
                let memory = unsafe { low.stopped() };
                for chunk in src.chunks_exact(bytes) {
                    devices.output(self.port, bytes, scalar(chunk), memory)?;
                    if devices.exited {
                        break;
                    }
                }
            }
        }
        Ok(())
    }
}

fn stopped(cpu: &VcpuFd, why: impl std::fmt::Display) -> Error {
    let loc = cpu
        .get_regs()
        .map(|r| format!("{:#x}", r.rip))
        .unwrap_or_else(|_| "unknown".into());
    format!("KVM guest stopped at RIP={loc}: {why}").into()
}

fn execute(
    cpu: &mut VcpuFd,
    run_len: usize,
    devices: &mut Devices,
    low: &mut Ram,
) -> Result<(), Error> {
    // Interrupt hardware execution periodically even if a guest spins
    // without issuing a single port access.
    let _timer = timer::Wake::start()?;
    while !devices.exited {
        devices.check_timeout()?;
        let exit = cpu.run();
        devices.check_timeout()?;
        let packet = match exit {
            Ok(VcpuExit::IoOut(port, data)) => PortExit {
                port,
                len: data.len(),
                data: Payload::Write(data.as_ptr()),
            },
            Ok(VcpuExit::IoIn(port, data)) => PortExit {
                port,
                len: data.len(),
                data: Payload::Read(data.as_mut_ptr()),
            },
            Ok(VcpuExit::Intr) => continue,
            Err(e) if matches!(e.errno(), libc::EINTR | libc::EAGAIN) => continue,
            Err(e) => return Err(stopped(cpu, format!("KVM_RUN: {e}"))),
            Ok(VcpuExit::Hlt) => return Err(stopped(cpu, "unexpected HLT before guest exit")),
            Ok(VcpuExit::Shutdown) => return Err(stopped(cpu, "shutdown or triple fault")),
            Ok(VcpuExit::MmioRead(address, data)) => {
                let n = data.len();
                return Err(stopped(
                    cpu,
                    format!("unmapped {n}-byte MMIO read at {address:#x}"),
                ));
            }
            Ok(VcpuExit::MmioWrite(address, data)) => {
                let n = data.len();
                return Err(stopped(
                    cpu,
                    format!("unmapped {n}-byte MMIO write at {address:#x}"),
                ));
            }
            Ok(VcpuExit::FailEntry(code, cpu_id)) => {
                return Err(stopped(
                    cpu,
                    format!("hardware entry failure {code:#x} on CPU {cpu_id}"),
                ));
            }
            _ => {
                let reason = cpu.get_kvm_run().exit_reason;
                return Err(stopped(cpu, format!("unexpected exit {reason}")));
            }
        };
        // SAFETY: no intervening run or fd changes. Both slices point to
        // this vCPU's run mapping and are discarded before re-entry.
        unsafe { packet.dispatch(cpu, run_len, devices, low) }.map_err(|e| stopped(cpu, e))?;
    }
    Ok(())
}

pub(super) fn run(image: &Image, devices: &mut Devices) -> Result<(), Error> {
    let host = Host::open()?;
    let end = IMAGE_BASE
        .checked_add(IMAGE_LIMIT)
        .ok_or("KVM: invalid image size")?;
    if RAM_END > IDENTITY
        || IMAGE_BASE < (1u64 << 32)
        || (image.entry >= RAM_END && !(IMAGE_BASE..end).contains(&image.entry))
    {
        return Err("KVM: invalid direct-boot address layout".into());
    }
    // Declaration order matters. All paths drop the vCPU and VM before
    // releasing either mapping, including failed registration and timeout.
    let mut low = Ram::allocate(RAM_END)?;
    let mut high = Ram::allocate(IMAGE_LIMIT)?;
    // SAFETY: the fresh private mappings have no users or registered slots.
    unsafe {
        image.prepare_hardware(devices, low.stopped(), high.stopped())?;
    }
    let vm = host.create()?;
    for slot in [low.region(0, 0)?, high.region(1, IMAGE_BASE)?] {
        // SAFETY: disjoint aligned ranges live until after vm is dropped.
        // There is one vCPU and no DMA. Host access ends before each run.
        step("register guest RAM", unsafe {
            vm.set_user_memory_region(slot)
        })?;
    }
    let mut cpu = step("create vCPU", vm.create_vcpu(0))?;
    step("configure CPUID", cpu.set_cpuid2(&host.cpuid))?;
    let reset = step("read reset state", cpu.get_sregs())?;
    let (state, regs, fpu) = registers(image.entry, reset);
    step("enter long mode", cpu.set_sregs(&state))?;
    step("initialise registers", cpu.set_regs(&regs))?;
    step("initialise FPU", cpu.set_fpu(&fpu))?;
    execute(&mut cpu, host.run_len, devices, &mut low)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_boot_matches_the_windows_x64_call_abi_and_flat_gdt() {
        let entry = IMAGE_BASE + 0x1000;
        let (s, r, f) = registers(entry, kvm_sregs::default());
        assert_eq!(
            (r.rip, r.rsp, r.rcx, r.rflags),
            (entry, STACK_TOP - 40, COOKIE, 2)
        );
        assert_eq!(r.rsp % 16, 8);
        assert_eq!((s.gdt.base, s.gdt.limit), (GDT, 23));
        assert_eq!(
            (s.cs.selector, s.cs.type_, s.cs.db, s.cs.l, s.cs.g),
            (8, 11, 0, 1, 1)
        );
        assert_eq!(s.cs.limit, u32::MAX);
        for segment in [s.ss, s.ds, s.es, s.fs, s.gs] {
            assert_eq!(
                (
                    segment.selector,
                    segment.type_,
                    segment.db,
                    segment.l,
                    segment.g
                ),
                (16, 3, 1, 0, 1)
            );
            assert_eq!(
                (
                    segment.present,
                    segment.s,
                    segment.dpl,
                    segment.base,
                    segment.limit
                ),
                (1, 1, 0, 0, u32::MAX)
            );
        }
        assert_eq!(
            (s.cr0, s.cr3, s.cr4, s.efer),
            (0x8001_0023, PML4, 0x620, 0xd00)
        );
        assert_eq!((f.fcw, f.mxcsr), (0x37f, 0x1f80));
    }

    #[test]
    fn ram_is_private_aligned_zeroed_and_bounded() {
        assert!(Ram::allocate(0).is_err());
        assert!(Ram::allocate(PAGE as u64 - 1).is_err());
        let mut a = Ram::allocate(PAGE as u64).unwrap();
        let mut b = Ram::allocate(PAGE as u64).unwrap();
        let low = a.region(0, 0).unwrap();
        let high = b.region(1, IMAGE_BASE).unwrap();
        assert_ne!(low.userspace_addr, high.userspace_addr);
        assert_eq!(low.userspace_addr % 4096, 0);
        assert_eq!(high.userspace_addr % 4096, 0);
        assert_eq!(
            (
                high.slot,
                high.flags,
                high.guest_phys_addr,
                high.memory_size
            ),
            (1, 0, IMAGE_BASE, 4096)
        );
        assert!(a.region(0, 1).is_err());
        assert!(a.region(1, u64::MAX - 4095).is_err());
        // SAFETY: neither of the separate mappings is registered in a VM.
        unsafe {
            assert!(a.stopped().iter().all(|b| *b == 0));
            a.stopped()[PAGE - 1] = 0x42;
            assert_eq!(b.stopped()[PAGE - 1], 0);
        }
    }

    #[test]
    fn repeated_pio_uses_the_hardware_width_and_rejects_truncated_pages() {
        assert_eq!(scalar(&[0xd8]), 0xd8);
        assert_eq!(scalar(&[0x66, 0x89]), 0x8966);
        assert_eq!(scalar(&[1, 2, 3, 4]), 0x04030201);
        assert_eq!(width(1, 4, 4, 4096, 8192).unwrap(), 1);
        assert_eq!(width(2, 2, 4, 4096, 8192).unwrap(), 2);
        assert_eq!(width(4, 1, 4, 4096, 8192).unwrap(), 4);
        assert_eq!(width(4, 1024, 4096, 4096, 8192).unwrap(), 4);
        for (sz, count, len, off) in [
            (1, 0, 0, 4096),
            (3, 1, 3, 4096),
            (8, 1, 8, 4096),
            (1, 8, 7, 4096),
            (4, 2, 8, 8185),
            (2, 1, 2, 0),
            (1, 1, 1, u64::MAX),
            (1, 4097, 4097, 4096),
            (4, u32::MAX, 4, 4096),
        ] {
            assert!(width(sz, count, len, off, 8192).is_err());
        }
    }
}
