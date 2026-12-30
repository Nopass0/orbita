#![no_std]

// LLVM assembles different codegen units independently. Give each gate
// exactly the same definitions and remove them before the next block.
macro_rules! vector_asm {
    (with $avx:path, $body:literal $(, $name:ident = $kind:ident $value:expr)* $(,)?) => {
        core::arch::global_asm!(
            include_str!("vectors.S"),
            $body,
            ".purgem orb_save_vectors",
            ".purgem orb_restore_vectors",
            ".purgem orb_kernel_fp_env",
            avx = sym $avx,
            clean = sym crate::cpu::CLEAN_VECTORS,
            $($name = $kind $value,)*
        );
    };
    ($($args:tt)*) => {
        vector_asm!(with crate::cpu::AVX_ENABLED, $($args)*);
    };
}

#[cfg(feature = "private-fault-summary")]
pub mod private_fault;
#[cfg(feature = "desktop-breakpoint")]
pub mod breakpoint;
#[cfg(feature = "bsp-stack")]
pub mod bsp_stack;
pub mod smp_ap;
pub mod ap_user;
pub mod gdt;
pub mod syscall;
pub mod tsc;
pub mod user_timer;
pub mod vector_state;
#[cfg(test)]
mod vector_tests;

pub mod cpu {
    use core::arch::asm;
    use core::fmt::Write as _;
    use core::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};

    pub(crate) const VECTOR_BYTES: usize = 512 + 16 * 16;

    // The gate reads this byte directly with interrupts masked. It is
    // immutable after publication, including while a worker is online.
    #[unsafe(link_section = ".data")]
    pub(crate) static AVX_ENABLED: AtomicU8 = AtomicU8::new(0);

    /// Select the AVX state format on the BSP and every future user AP.
    ///
    /// # Safety
    /// Call once, after enabling AVX with CR4.OSXSAVE and XCR0=7 on
    /// the BSP, before any user entry or AP startup. All APs must enable
    /// this same state before admission. It must remain enabled thereafter.
    pub unsafe fn publish_avx_enabled() {
        AVX_ENABLED.store(1, Ordering::Release);
    }

    /// Whether user contexts preserve all 16 YMM registers on this system.
    pub fn avx_enabled() -> bool {
        AVX_ENABLED.load(Ordering::Acquire) != 0
    }

    #[repr(C, align(16))]
    pub(crate) struct InitialVectors([u8; VECTOR_BYTES]);

    // A fresh image receives architectural defaults and no register
    // contents from its loader. FXRSTOR also overwrites empty x87 slots.
    pub(crate) static CLEAN_VECTORS: InitialVectors = {
        let mut image = [0; VECTOR_BYTES];
        image[0] = 0x7f;
        image[1] = 0x03;
        image[24] = 0x80;
        image[25] = 0x1f;
        InitialVectors(image)
    };

    // Preserve Win64 shadow space, the full vector image and stack alignment.
    const FAULT_SCRATCH: usize = 32 + VECTOR_BYTES + 8;

    // The permanent halt path lives in assembly so panic and fatal boot
    // failures can jump into a minimal, deterministic stop loop.
    vector_asm!(
        r#"
        .global orbita_x86_64_halt_forever
        .global orbita_x86_64_irq_stub
        .global orbita_x86_64_net_irq_stub
        .global orbita_x86_64_timer_irq_stub
        .global orbita_x86_64_spurious_irq_stub
        .global orbita_x86_64_invalid_opcode_stub
        .global orbita_x86_64_double_fault_stub
        .global orbita_x86_64_general_protection_stub
        .global orbita_x86_64_page_fault_stub
    orbita_x86_64_halt_forever:
        cli
    2:
        hlt
        jmp 2b

    orbita_x86_64_irq_stub:
        iretq

    orbita_x86_64_net_irq_stub:
        push rax
        mov rax, [rip + {cause}]
        test rax, rax
        jz 4f
        mov eax, [rax]
        or dword ptr [rip + {events}], eax
    4:
        mov rax, [rip + {lapic}]
        test rax, rax
        jz 5f
        mov dword ptr [rax + 0xb0], 0
    5:
        pop rax
        iretq

    orbita_x86_64_timer_irq_stub:
        push rax
        mov rax, [rip + {lapic}]
        test rax, rax
        jz 3f
        mov dword ptr [rax + 0xb0], 0
        cmp word ptr [rsp + 16], 0x1b
        je 6f  # IA-32 has the regular timer, no 64-bit upcall.
        cmp word ptr [rsp + 16], 0x2b
        jne 3f
        mov rax, [rsp + 8]
        cmp rax, [rip + {begin}]
        jb 6f
        cmp rax, [rip + {end}]
        jae 6f
        cmp qword ptr [rip + {resume}], 0
        jne 6f
        mov [rip + {resume}], rax
        mov rax, [rip + {handler}]
        mov [rsp + 8], rax
    6:
        cmp qword ptr [rip + {tick}], 0
        je 3f
        pop rax
        jmp orbita_timer_preempt
    3:
        pop rax
        iretq

    orbita_x86_64_spurious_irq_stub:
        iretq

    // Normalize the CPU fault frame for the shared diagnostic handler.
    // Win64 kernel ABI: 1st integer argument travels in rcx, 2nd in rdx.
    // At stub entry the CPU frame is [err][rip][cs][rflags][rsp][ss] and
    // rsp is 16-byte aligned; reserve the 32-byte shadow store so the
    // call lands on a conventionally aligned stack.
    orbita_x86_64_invalid_opcode_stub:
        push 0              # #UD has no hardware error code
        mov rcx, 6
        jmp 8f
    orbita_x86_64_double_fault_stub:
        mov rcx, 8
        jmp 8f

    orbita_x86_64_general_protection_stub:
        mov rcx, 13
        jmp 8f

    orbita_x86_64_page_fault_stub:
        cmp qword ptr [rip + {page_handler}], 0
        je 7f
        # A recoverable fault can interrupt either ring, including a kernel
        # copy to user memory. Preserve Win64 volatile GPRs and all FPU state.
        push rax
        push rcx
        push rdx
        push r8
        push r9
        push r10
        push r11
        sub rsp, {fault_scratch}
        orb_save_vectors rsp, 32
        orb_kernel_fp_env
        cld
        mov rcx, cr2
        mov rdx, [rsp + {fault_error}]
        .if {primary_stop}
        # Only non-present CPL3 accesses may suspend. Stack writes are
        # range-checked by the opt-in callback. The ordinary repair hook
        # still handles protection faults, including private fork writes.
        cmp word ptr [rsp + {fault_cs}], 0x2b
        jne 41f
        cmp qword ptr [rip + {page_stop}], 0
        je 41f
        cmp rdx, 4
        je 40f
        .if {stack_stop}
        cmp rdx, 6
        je 40f
        .endif
        cmp rdx, 20
        jne 41f
    40:
        call qword ptr [rip + {page_stop}]
        test al, al
        jz 42f
        mov al, 2
        jmp 43f
    42:
        mov rcx, cr2
        mov rdx, [rsp + {fault_error}]
    41:
        .endif
        call qword ptr [rip + {page_handler}]
    43:
        orb_restore_vectors rsp, 32
        .if {primary_stop}
        cmp al, 1           # 0 fatal, 1 repaired, 2 stop
        .else
        test al, al
        .endif
        lea rsp, [rsp + {fault_scratch}]
        pop r11
        pop r10
        pop r9
        pop r8
        pop rdx
        pop rcx
        pop rax
        .if {primary_stop}
        jb 7f
        je 44f
        add rsp, 8          # leave exactly the CPL3 interrupt frame
        jmp orbita_interrupt_stop
    44:
        .else
        jz 7f
        .endif
        add rsp, 8          # discard hardware error code
        iretq
    7:
        mov rcx, 14
    8:
        cld
        orb_kernel_fp_env
        mov rdx, rsp
        sub rsp, 32
        call orbita_x86_64_on_cpu_fault
        add rsp, 32
        iretq
    "#,
        fault_scratch = const FAULT_SCRATCH,
        fault_error = const FAULT_SCRATCH + 7 * 8,
        fault_cs = const FAULT_SCRATCH + 7 * 8 + 16,
        primary_stop = const cfg!(feature = "primary-stop") as usize,
        stack_stop = const cfg!(feature = "stack-stop") as usize,
        page_stop = sym PAGE_STOP,
        page_handler = sym PAGE_HANDLER,
        cause = sym NET_CAUSE,
        events = sym NET_EVENTS,
        lapic = sym crate::user_timer::LAPIC,
        tick = sym crate::user_timer::TICK,
        begin = sym crate::user_timer::BEGIN,
        end = sym crate::user_timer::END,
        resume = sym crate::user_timer::RESUME,
        handler = sym crate::user_timer::HANDLER,
    );

    static PAGE_HANDLER: AtomicU64 = AtomicU64::new(0);
    static PAGE_STOP: AtomicU64 = AtomicU64::new(0);

    /// Install the optional 64-bit CPL3 non-present fault stop gate.
    ///
    /// # Safety
    /// Install once before user entry. Accept only an active BSP context
    /// whose caller can consume the complete saved user frame. The callback
    /// must only record a request, never block, access userspace or perform
    /// I/O. A true result unwinds to the trusted caller without repairing
    /// the translation. The caller must revalidate before resuming.
    #[cfg(feature = "primary-stop")]
    pub unsafe fn install_page_stop(handler: extern "win64" fn(u64, u64) -> bool) {
        PAGE_STOP.store(handler as usize as u64, Ordering::Release);
    }

    /// Enable supervisor write protection and install the BSP page-fault hook.
    ///
    /// # Safety
    /// The callback must accept CR2 and the hardware error code, and return
    /// true only after repairing and invalidating the faulting translation.
    /// Install with interrupts disabled after switching to kernel page tables.
    pub unsafe fn install_page_handler(handler: extern "win64" fn(u64, u64) -> bool) {
        PAGE_HANDLER.store(handler as usize as u64, Ordering::Release);
        unsafe {
            asm!("mov rax, cr0", "bts rax, 16", "mov cr0, rax", out("rax") _, options(nostack));
        }
    }

    static NET_CAUSE: AtomicU64 = AtomicU64::new(0);
    static NET_EVENTS: AtomicU32 = AtomicU32::new(0);

    /// Address of the BSP PCI interrupt entry, which reads a clear-on-read register.
    pub fn net_irq_stub_addr() -> u64 {
        orbita_x86_64_net_irq_stub as *const () as usize as u64
    }

    /// Install the clear-on-read PCI interrupt cause register.
    ///
    /// # Safety
    /// The register must stay mapped for the lifetime of the route. The route
    /// must target this BSP alone and be masked during installation.
    pub unsafe fn set_net_cause(address: u64) {
        NET_CAUSE.store(address, Ordering::Release);
    }

    /// Take pending causes with interrupts masked on the BSP.
    pub fn take_net_events() -> u32 {
        NET_EVENTS.swap(0, Ordering::AcqRel)
    }

    unsafe extern "C" {
        fn orbita_x86_64_halt_forever() -> !;
        fn orbita_x86_64_irq_stub() -> !;
        fn orbita_x86_64_net_irq_stub() -> !;
        fn orbita_x86_64_timer_irq_stub() -> !;
        fn orbita_x86_64_spurious_irq_stub() -> !;
        fn orbita_x86_64_invalid_opcode_stub() -> !;
        fn orbita_x86_64_double_fault_stub() -> !;
        fn orbita_x86_64_general_protection_stub() -> !;
        fn orbita_x86_64_page_fault_stub() -> !;
    }

    /// CPU fault frame with an error code. The stub supplies zero when
    /// hardware does not push one.
    #[derive(Debug, Copy, Clone)]
    #[repr(C, packed)]
    pub struct FaultFrame {
        pub error_code: u64,
        pub rip: u64,
        pub cs: u64,
        pub rflags: u64,
        pub rsp: u64,
        pub ss: u64,
    }

    /// Name for a CPU-fault vector handled by the bootstrap IDT.
    const fn fault_name(vector: u64) -> &'static str {
        match vector {
            3 => "#BP breakpoint",
            6 => "#UD invalid opcode",
            8 => "#DF double fault",
            13 => "#GP general protection",
            14 => "#PF page fault",
            _ => "fault",
        }
    }

    /// Writes `value` as `width` hexadecimal digits (zero padded).
    fn write_hex(out: &mut impl core::fmt::Write, value: u64) {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut buf = [0u8; 16];
        let mut at = buf.len();
        let mut rest = value;
        loop {
            at -= 1;
            buf[at] = DIGITS[(rest & 0xF) as usize];
            rest >>= 4;
            if rest == 0 {
                break;
            }
        }
        for byte in &buf[at..] {
            let _ = out.write_char(*byte as char);
        }
    }

    // A CPL3 fault may itself be an instruction fetch from an unmapped
    // page. Reading either saved user address here would fault in CPL0
    // before the user process can be terminated.
    fn kernel_dump_allowed(cs: u64, at: u64, len: u64) -> bool {
        cs & 3 == 0
            && at >= 4096
            && len <= 4096 - (at & 4095)
            && at.checked_add(len).is_some()
    }

    /// Publish only the relation to the active syscall stack. The saved RSP
    /// may be invalid, so this classification never reads through it.
    #[cfg(any(test, all(feature = "private-fault-summary", target_os = "uefi")))]
    fn syscall_stack_area(top: u64, rsp: u64) -> &'static str {
        stack_area(top, crate::syscall::KERNEL_STACK_BYTES as u64, rsp)
    }

    #[cfg(any(test, all(feature = "private-fault-summary", target_os = "uefi")))]
    fn stack_area(top: u64, bytes: u64, rsp: u64) -> &'static str {
        match top.checked_sub(rsp) {
            Some(used) if used.saturating_add(4096) <= bytes => "inside",
            Some(used) if used <= bytes => "edge",
            Some(used) if used < bytes + 4096 => "below",
            _ => "other",
        }
    }

    // A second fault during a diagnostic read masks the original exception.
    // In particular neither IP nor SP needs to be readable after #PF or #DF.
    fn diagnostic_reads_allowed(vector: u64, cs: u64, at: u64, len: u64) -> bool {
        !matches!(vector, 8 | 14) && kernel_dump_allowed(cs, at, len)
    }

    /// Best-effort hex dump for fatal kernel faults only.
    fn dump_bytes(out: &mut impl core::fmt::Write, addr: u64, count: usize) {
        // SAFETY: best-effort diagnostic read in a fatal handler.
        let bytes = unsafe { core::slice::from_raw_parts(addr as *const u8, count) };
        for byte in bytes {
            const DIGITS: &[u8; 16] = b"0123456789abcdef";
            let _ = out.write_char(DIGITS[(byte >> 4) as usize] as char);
            let _ = out.write_char(DIGITS[(byte & 0xF) as usize] as char);
            let _ = out.write_char(' ');
        }
    }

    /// Entry called by the CPU-fault stubs. Prints the fault to the serial
    /// console (port I/O only — safe even with broken paging). A fault
    /// from ring 3 while a user execution is active KILLS the process and
    /// resumes the kernel (roadmap A.7: app crash ≠ OS crash); any other
    /// fault is fatal for the kernel and halts.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn orbita_x86_64_on_cpu_fault(vector: u64, frame: *const FaultFrame) {
        let frame = unsafe { *frame };
        let mut serial = crate::serial::SerialPort::com1();
        let active = (frame.cs & 3) == 3 && crate::syscall::ring3_active();
        #[cfg(feature = "private-fault-summary")]
        let redacted = active && crate::private_fault::record(
            read_cr3(),
            vector,
            frame.error_code,
            if vector == 14 { read_cr2() } else { 0 },
            frame.rsp,
        );
        #[cfg(not(feature = "private-fault-summary"))]
        let redacted = false;
        if redacted {
            serial.write_line("Orbita OS FAULT: private user task");
        } else {
            let _ = serial.write_str("Orbita OS FAULT: ");
            let _ = serial.write_str(fault_name(vector));
            let _ = serial.write_str(" rip=0x");
            write_hex(&mut serial, frame.rip);
            if vector == 14 {
                let _ = serial.write_str(" cr2=0x");
                write_hex(&mut serial, read_cr2());
            }
            let _ = serial.write_str(" err=0x");
            write_hex(&mut serial, frame.error_code);
            let _ = serial.write_str(" cs=0x");
            write_hex(&mut serial, frame.cs & 0xFFFF);
            let _ = serial.write_str(" rsp=0x");
            write_hex(&mut serial, frame.rsp);
            // The COFF linker supplies this image-local anchor. Only the
            // fatal kernel path can report an offset in the private log.
            #[cfg(all(feature = "private-fault-summary", target_os = "uefi"))]
            if frame.cs & 0xFFFF == crate::gdt::KERNEL_CODE_SELECTOR as u64 {
                unsafe extern "C" { static __ImageBase: u8; }
                let base = core::ptr::addr_of!(__ImageBase) as u64;
                if let Some(rva) = frame.rip.checked_sub(base) {
                    let _ = serial.write_str(" rva=0x");
                    write_hex(&mut serial, rva);
                } else {
                    let _ = serial.write_str(" rva=below");
                }
                let _ = serial.write_str(" syscall_stack=");
                let _ = serial.write_str(syscall_stack_area(
                    crate::syscall::kernel_stack_top(), frame.rsp,
                ));
                #[cfg(feature = "bsp-stack")]
                {
                    let _ = serial.write_str(" boot_stack=");
                    let _ = serial.write_str(stack_area(
                        crate::bsp_stack::top(), crate::bsp_stack::BYTES as u64, frame.rsp,
                    ));
                    let _ = serial.write_str(" gate_stack=");
                    let _ = serial.write_str(crate::gdt::gate_stack(frame.rsp));
                }
            }
            if diagnostic_reads_allowed(vector, frame.cs, frame.rip, 16) {
                let _ = serial.write_str(" code=");
                // SAFETY: best-effort diagnostic in a fatal kernel handler.
                dump_bytes(&mut serial, frame.rip, 16);
            }
            serial.write_byte(b'\r');
            serial.write_byte(b'\n');
        }
        // User-mode fault during a ring-3 execution: kill the process,
        // the kernel keeps running.
        if active {
            serial.write_line("Orbita OS: user-mode fault - killing process, kernel continues");
            // SAFETY: ring3_active() guarantees a saved kernel context.
            unsafe { crate::syscall::kill_ring3_from_fault() }
        }
        if diagnostic_reads_allowed(vector, frame.cs, frame.rsp, 32) {
            let _ = serial.write_str("stack=");
            // SAFETY: best-effort diagnostic in a fatal kernel handler.
            dump_bytes(&mut serial, frame.rsp, 32);
            serial.write_byte(b'\r');
            serial.write_byte(b'\n');
        }
        halt_forever()
    }

    #[test]
    fn fatal_page_and_double_faults_never_dereference_saved_addresses() {
        let cs = crate::gdt::KERNEL_CODE_SELECTOR as u64;
        for vector in [8, 14] {
            assert!(!diagnostic_reads_allowed(vector, cs, 0x5000, 16));
            assert!(!diagnostic_reads_allowed(vector, cs, 0x5000, 32));
        }
        assert!(diagnostic_reads_allowed(6, cs, 0x5000, 16));
        let top = 0x1800_0000;
        let bottom = top - crate::syscall::KERNEL_STACK_BYTES as u64;
        for (rsp, area) in [
            (top, "inside"), (bottom + 4096, "inside"), (bottom + 4095, "edge"),
            (bottom, "edge"), (bottom - 1, "below"), (bottom - 4096, "other"),
            (0, "other"), (u64::MAX, "other"),
        ] {
            assert_eq!(syscall_stack_area(top, rsp), area);
        }
        #[cfg(feature = "bsp-stack")]
        {
            let top = crate::bsp_stack::top();
            let bytes = crate::bsp_stack::BYTES as u64;
            assert_eq!(stack_area(top, bytes, top - 128 * 1024), "inside");
            assert_eq!(stack_area(top, bytes, top - bytes), "edge");
            assert_eq!(stack_area(top, bytes, top - bytes - 1), "below");
            assert_eq!(stack_area(top, bytes, top + 1), "other");
        }
    }

    #[test]
    fn fault_diagnostics_never_dereference_user_rip_or_rsp() {
        for cs in [crate::gdt::USER_CODE32_SELECTOR, crate::gdt::USER_CODE64_SELECTOR] {
            for at in [0, 0x1000, 0x1234_5000, 0x4000_0fff, u64::MAX] {
                assert!(!kernel_dump_allowed(cs as u64, at, 16));
                assert!(!kernel_dump_allowed(cs as u64, at, 32));
            }
        }
        let cs = crate::gdt::KERNEL_CODE_SELECTOR as u64;
        assert!(kernel_dump_allowed(cs, 0x1ff0, 16));
        assert!(!kernel_dump_allowed(cs, 0x1ff0, 32));
        assert!(!kernel_dump_allowed(cs, u64::MAX - 15, 16));
    }

    #[inline]
    pub fn pause() {
        unsafe {
            asm!("pause", options(nomem, nostack, preserves_flags));
        }
    }

    #[inline]
    pub fn disable_interrupts() {
        unsafe {
            asm!("cli", options(nomem, nostack, preserves_flags));
        }
    }

    #[inline]
    pub fn enable_interrupts() {
        unsafe {
            asm!("sti", options(nomem, nostack, preserves_flags));
        }
    }

    #[inline]
    pub fn halt_forever() -> ! {
        unsafe { orbita_x86_64_halt_forever() }
    }

    #[inline]
    pub fn irq_stub_addr() -> u64 {
        orbita_x86_64_irq_stub as *const () as usize as u64
    }

    #[inline]
    pub fn timer_irq_stub_addr() -> u64 {
        orbita_x86_64_timer_irq_stub as *const () as usize as u64
    }

    #[inline]
    pub fn spurious_irq_stub_addr() -> u64 {
        orbita_x86_64_spurious_irq_stub as *const () as usize as u64
    }

    /// Entry address for #UD, which carries no hardware error code.
    #[inline]
    pub fn invalid_opcode_stub_addr() -> u64 {
        orbita_x86_64_invalid_opcode_stub as *const () as usize as u64
    }

    #[inline]
    pub fn double_fault_stub_addr() -> u64 {
        orbita_x86_64_double_fault_stub as *const () as usize as u64
    }

    #[inline]
    pub fn general_protection_stub_addr() -> u64 {
        orbita_x86_64_general_protection_stub as *const () as usize as u64
    }

    #[inline]
    pub fn page_fault_stub_addr() -> u64 {
        orbita_x86_64_page_fault_stub as *const () as usize as u64
    }

    /// Faulting address of the last #PF (page-fault register).
    #[inline]
    pub fn read_cr2() -> u64 {
        let value: u64;
        unsafe {
            asm!("mov {0}, cr2", out(reg) value, options(nomem, nostack, preserves_flags));
        }
        value
    }

    /// Current page-table root (CR3).
    #[inline]
    pub fn read_cr3() -> u64 {
        let value: u64;
        unsafe {
            asm!("mov {0}, cr3", out(reg) value, options(nomem, nostack, preserves_flags));
        }
        value
    }

    /// Control register CR4 (architectural feature enables).
    #[inline]
    pub fn read_cr4() -> u64 {
        let value: u64;
        unsafe {
            asm!("mov {0}, cr4", out(reg) value, options(nomem, nostack, preserves_flags));
        }
        value
    }
}

pub mod serial {
    use core::arch::asm;
    use core::arch::x86_64::{__cpuid, CpuidResult};
    use core::fmt::{self, Write};

    const COM1_BASE: u16 = 0x3F8;
    const DATA: u16 = COM1_BASE;
    const INTERRUPT_ENABLE: u16 = COM1_BASE + 1;
    const FIFO_CONTROL: u16 = COM1_BASE + 2;
    const INTERRUPT_ID: u16 = COM1_BASE + 2;
    const LINE_CONTROL: u16 = COM1_BASE + 3;
    const MODEM_CONTROL: u16 = COM1_BASE + 4;
    const LINE_STATUS: u16 = COM1_BASE + 5;

    // The FIFO control register is write-only. On a 16550A the top two
    // bits of IIR confirm working FIFOs. Only accept documented interrupt
    // IDs, not e.g. a readback of FCR (0xc7) or a floating bus (0xff).
    const fn tx_limit(iir: u8) -> u8 {
        match iir {
            0xc0 | 0xc1 | 0xc2 | 0xc4 | 0xc6 | 0xcc => 16,
            _ => 1,
        }
    }

    // Room is valid only during a single call holding the console lock.
    // There are no buffered bytes left to flush on panic or early return.
    struct Transmission<F> {
        limit: u8,
        room: u8,
        send: F,
    }

    impl<F: FnMut(bool, &[u8])> Transmission<F> {
        fn bytes(&mut self, mut bytes: &[u8]) {
            while !bytes.is_empty() {
                let poll = self.room == 0;
                if poll { self.room = self.limit; }
                let len = bytes.len().min(usize::from(self.room));
                let (batch, rest) = bytes.split_at(len);
                (self.send)(poll, batch);
                self.room -= len as u8;
                bytes = rest;
            }
        }

        fn line(&mut self, args: fmt::Arguments<'_>) {
            let _ = self.write_fmt(args);
            self.bytes(b"\r\n");
        }

        // Routine telemetry can combine tiny formatter fragments into
        // full FIFO writes. Never use this for panic or fault reporting:
        // those paths must publish each fragment before the next one.
        fn record(&mut self, args: fmt::Arguments<'_>) {
            if self.limit != 16 {
                return self.line(args);
            }
            let mut fifo = [0u8; 16];
            let mut used = 0;
            let mut fragments = Transmission {
                limit: 16,
                room: 0,
                send: |_, bytes: &[u8]| {
                    let end = used + bytes.len();
                    fifo[used..end].copy_from_slice(bytes);
                    used = end;
                    if used == fifo.len() {
                        self.bytes(&fifo);
                        used = 0;
                    }
                },
            };
            // Use the ordinary UTF-8/CRLF encoding, including on fmt::Error.
            fragments.line(args);
            self.bytes(&fifo[..used]);
        }
    }

    impl<F: FnMut(bool, &[u8])> Write for Transmission<F> {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            // Send each fragment before the formatter can fail or panic.
            // Slice bytes, not str: a FIFO boundary may split a UTF-8 code point.
            for (i, part) in s.as_bytes().split(|&byte| byte == b'\n').enumerate() {
                if i != 0 { self.bytes(b"\r\n"); }
                self.bytes(part);
            }
            Ok(())
        }
    }

    #[inline]
    unsafe fn rep_outsb(port: u16, bytes: &[u8]) {
        // OUTSB reads the live slice in order (DF is clear on entry to
        // Rust inline asm). Account for both modified registers, including
        // Win64's nonvolatile RSI. This block reads memory, unlike out8.
        unsafe {
            asm!(
                "rep outsb",
                in("dx") port,
                inout("rsi") bytes.as_ptr() => _,
                inout("rcx") bytes.len() => _,
                options(readonly, nostack, preserves_flags),
            );
        }
    }

    #[inline]
    unsafe fn out8(port: u16, value: u8) {
        unsafe {
            asm!(
                "out dx, al",
                in("dx") port,
                in("al") value,
                options(nomem, nostack, preserves_flags),
            );
        }
    }

    #[inline]
    unsafe fn in8(port: u16) -> u8 {
        let value: u8;
        unsafe {
            asm!(
                "in al, dx",
                in("dx") port,
                out("al") value,
                options(nomem, nostack, preserves_flags),
            );
        }
        value
    }

    #[derive(Debug, Copy, Clone)]
    pub struct SerialPort {
        base: u16,
        limit: u8,
        kvm_out: bool,
    }

    /// Data was lost or damaged in the UART receive FIFO.
    #[derive(Debug, Clone, Copy)]
    pub struct SerialInputError;

    impl SerialPort {
        pub const fn com1() -> Self {
            Self { base: COM1_BASE, limit: 1, kvm_out: false }
        }

        pub fn init(&mut self) {
            let iir = unsafe {
                out8(INTERRUPT_ENABLE, 0x00);
                out8(LINE_CONTROL, 0x80);
                out8(DATA, 0x03);
                out8(INTERRUPT_ENABLE, 0x00);
                out8(LINE_CONTROL, 0x03);
                out8(FIFO_CONTROL, 0xC7);
                out8(MODEM_CONTROL, 0x0B);
                in8(INTERRUPT_ID)
            };
            self.configure_tx(iir, __cpuid);
        }

        fn configure_tx(&mut self, iir: u8, mut cpuid: impl FnMut(u32) -> CpuidResult) {
            self.limit = tx_limit(iir);
            // KVM's fast PIO path handles scalar OUT. String I/O goes
            // through the instruction emulator, even with a working FIFO.
            // The hypervisor signature uses EBX, ECX, EDX in that order.
            self.kvm_out = self.limit == 16
                && cfg!(feature = "test-serial-out")
                && cpuid(1).ecx & (1 << 31) != 0
                && {
                    let id = cpuid(0x4000_0000);
                    id.ebx.to_le_bytes() == *b"KVMK"
                        && id.ecx.to_le_bytes() == *b"VMKV"
                        && id.edx.to_le_bytes() == *b"M\0\0\0"
                };
        }

        /// Number of bytes allowed after each empty-transmitter indication.
        pub const fn tx_limit(&self) -> u8 { self.limit }

        /// Selected transmit path. Single bytes always use scalar OUT,
        /// including echo and writes to an unprobed fault console.
        pub const fn tx_mode(&self) -> &'static str {
            if self.limit == 1 { "byte" } else if self.kvm_out { "kvm-out" } else { "rep" }
        }

        #[inline]
        fn write_batch(&self, bytes: &[u8], mut out: impl FnMut(u8), rep: impl FnOnce(&[u8])) {
            if self.kvm_out || bytes.len() == 1 {
                for &byte in bytes { out(byte); }
            } else {
                rep(bytes);
            }
        }

        #[inline]
        fn send(&self, poll: bool, bytes: &[u8]) {
            debug_assert!(!bytes.is_empty() && bytes.len() <= usize::from(self.limit));
            if poll {
                // THRE denotes an empty transmit FIFO in FIFO mode.
                while unsafe { in8(LINE_STATUS) } & 0x20 == 0 {
                    core::hint::spin_loop();
                }
            }
            self.write_batch(
                bytes,
                |byte| unsafe { out8(self.base, byte) },
                |batch| unsafe { rep_outsb(self.base, batch) },
            );
        }

        fn transmission(&mut self) -> Transmission<impl FnMut(bool, &[u8]) + '_> {
            Transmission {
                limit: self.limit,
                room: 0,
                send: |poll, bytes: &[u8]| self.send(poll, bytes),
            }
        }

        /// Poll COM1 without waiting. Err indicates overrun, parity, framing
        /// or break, so the caller must discard the damaged input line.
        pub fn try_read(&mut self) -> Result<Option<u8>, SerialInputError> {
            // SAFETY: this serial port owns the UART registers at CPL 0.
            let status = unsafe { in8(LINE_STATUS) };
            if status == 0xff { return Ok(None); } // absent port
            let byte = (status & 1 != 0).then(|| unsafe { in8(self.base) });
            if status & 0x1e != 0 { Err(SerialInputError) } else { Ok(byte) }
        }

        pub fn write_byte(&mut self, byte: u8) {
            self.send(true, &[byte]);
        }

        pub fn write_line(&mut self, message: &str) {
            self.write_line_fmt(format_args!("{message}"));
        }

        /// Write a formatted line with CRLF. Formatting fragments share one
        /// transmitter budget, with no heap allocation or deferred output.
        pub fn write_line_fmt(&mut self, args: fmt::Arguments<'_>) {
            self.transmission().line(args);
        }

        /// Write one routine diagnostic record in whole FIFO batches.
        /// Up to 15 bytes can be held on the stack during formatting.
        /// Use `write_line_fmt` for emergency, panic or fault diagnostics.
        pub fn write_record_fmt(&mut self, args: fmt::Arguments<'_>) {
            self.transmission().record(args);
        }
    }

    impl Write for SerialPort {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            self.transmission().write_str(s)
        }

        fn write_fmt(&mut self, args: fmt::Arguments<'_>) -> fmt::Result {
            self.transmission().write_fmt(args)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn com1_fallback_is_bytewise_before_probe_and_for_unknown_uart() {
            assert_eq!(SerialPort::com1().tx_limit(), 1);
            for status in [0x00, 0x01, 0x41, 0x81, 0xc7, 0xcf, 0xe1, 0xff] {
                assert_eq!(tx_limit(status), 1);
            }
            for status in [0xc0, 0xc1, 0xc2, 0xc4, 0xc6, 0xcc] {
                assert_eq!(tx_limit(status), 16);
            }
        }

        const KVM: &[u8; 12] = b"KVMKVMKVM\0\0\0";

        fn hypervisor(leaf: u32, signature: &[u8; 12]) -> CpuidResult {
            match leaf {
                1 => CpuidResult { eax: 0, ebx: 0, ecx: 1 << 31, edx: 0 },
                0x4000_0000 => CpuidResult {
                    eax: 0x4000_0001,
                    ebx: u32::from_le_bytes(signature[..4].try_into().unwrap()),
                    ecx: u32::from_le_bytes(signature[4..8].try_into().unwrap()),
                    edx: u32::from_le_bytes(signature[8..].try_into().unwrap()),
                },
                _ => panic!("unexpected CPUID leaf"),
            }
        }

        #[test]
        fn kvm_probe_requires_a_verified_fifo_and_respects_the_control_build() {
            let mut port = SerialPort::com1();
            assert_eq!(port.tx_mode(), "byte");
            for status in 0..=u8::MAX {
                let fifo = matches!(status, 0xc0 | 0xc1 | 0xc2 | 0xc4 | 0xc6 | 0xcc);
                let enabled = fifo && cfg!(feature = "test-serial-out");
                let mut calls = 0;
                port.configure_tx(status, |leaf| {
                    assert_eq!(leaf, [1, 0x4000_0000][calls]);
                    calls += 1;
                    hypervisor(leaf, KVM)
                });
                assert_eq!(calls, if enabled { 2 } else { 0 });
                assert_eq!(port.tx_limit(), if fifo { 16 } else { 1 });
                assert_eq!(port.tx_mode(), if enabled { "kvm-out" } else if fifo { "rep" } else { "byte" });
            }
        }

        #[test]
        fn bare_metal_tcg_and_partial_kvm_signatures_keep_string_io() {
            let mut port = SerialPort::com1();
            port.configure_tx(0xc1, |leaf| {
                assert_eq!(leaf, 1);
                CpuidResult { ecx: 0x7fff_ffff, ..hypervisor(leaf, KVM) }
            });
            assert_eq!(port.tx_mode(), "rep");
            for id in [b"TCGTCGTCGTCG", b"Microsoft Hv", b"KVMKVMKVM123"] {
                port.configure_tx(0xc1, |leaf| hypervisor(leaf, id));
                assert_eq!(port.tx_mode(), "rep");
            }
            for i in 0..KVM.len() {
                let mut id = *KVM;
                id[i] ^= 1;
                port.configure_tx(0xc1, |leaf| hypervisor(leaf, &id));
                assert_eq!(port.tx_mode(), "rep");
            }
        }

        #[test]
        fn pio_selection_preserves_fifo_polls_and_byte_order_including_a_single_byte_tail() {
            // UTF-8 crosses the first boundary and the final CRLF crosses the second.
            let expected = "0123456789abcdeГ\r\n0123456789ab\r\n".as_bytes();
            for (status, id) in [(0xff, KVM), (0xc1, KVM), (0xc1, b"TCGTCGTCGTCG")] {
                let mut port = SerialPort::com1();
                port.configure_tx(status, |leaf| hypervisor(leaf, id));
                let mut batches = expected.chunks(usize::from(port.tx_limit()));
                let mut tx = Transmission {
                    limit: port.tx_limit(), room: 0,
                    send: |poll: bool, bytes: &[u8]| {
                        assert!(poll);
                        assert_eq!(Some(bytes), batches.next());
                        let mut scalar = 0;
                        let mut string = false;
                        port.write_batch(bytes, |byte| {
                            assert_eq!(byte, bytes[scalar]);
                            scalar += 1;
                        }, |batch| {
                            assert_eq!(batch, bytes);
                            string = true;
                        });
                        let rep = port.tx_mode() == "rep" && bytes.len() > 1;
                        assert_eq!(string, rep);
                        assert_eq!(scalar, if rep { 0 } else { bytes.len() });
                    },
                };
                tx.record(format_args!("0123456789abcdeГ\n0123456789ab"));
                assert!(batches.next().is_none());
            }
        }

        #[test]
        fn formatted_utf8_and_crlf_respect_fifo_room_across_formatting_fragments() {
            let expected = "0123456789abcde\r\nГость 3440×1440\r\n".as_bytes();
            for limit in [1, 16] {
                let mut pos = 0;
                let mut tx = Transmission {
                    limit, room: 0,
                    send: |poll, bytes: &[u8]| {
                        assert_eq!(poll, pos % usize::from(limit) == 0);
                        assert!(!bytes.is_empty());
                        assert!(bytes.len() <= usize::from(limit) - pos % usize::from(limit));
                        assert_eq!(bytes, &expected[pos..pos + bytes.len()]);
                        pos += bytes.len();
                    },
                };
                tx.write_str("0123456789abcde\n").unwrap();
                let (width, height) = (3440, 1440);
                tx.line(format_args!("Гость {width}×{height}"));
                assert_eq!(pos, expected.len());
            }
        }

        #[test]
        fn uninterrupted_text_uses_full_batches_even_across_utf8_boundaries() {
            let text = "0123456789abcdeГ0123456789abcdef";
            for limit in [1, 16] {
                let mut expected = text.as_bytes().chunks(usize::from(limit));
                let mut tx = Transmission {
                    limit, room: 0,
                    send: |poll: bool, bytes: &[u8]| {
                        assert!(poll);
                        assert_eq!(Some(bytes), expected.next());
                    },
                };
                tx.write_str("").unwrap();
                tx.write_str(text).unwrap();
                assert_eq!(expected.next(), None);
            }
        }

        #[test]
        fn routine_records_combine_fragments_including_the_final_crlf() {
            fn check(args: fmt::Arguments<'_>, expected: &[u8]) {
                for limit in [1, 16] {
                    let mut batches = expected.chunks(usize::from(limit));
                    let mut tx = Transmission {
                        limit, room: 0,
                        send: |poll: bool, bytes: &[u8]| {
                            assert!(poll);
                            assert_eq!(Some(bytes), batches.next());
                        },
                    };
                    tx.record(args);
                    assert!(batches.next().is_none());
                }
            }
            let (name, pid, elapsed, pages) = ("telegram", 1u32, 0u64, 0u64);
            check(format_args!("desktop: load {name} pid={pid} mapping+image={elapsed}ms sdk_pages={pages}"),
                  b"desktop: load telegram pid=1 mapping+image=0ms sdk_pages=0\r\n");
            let (name, pid) = ("Окно", u32::MAX);
            check(format_args!("0123456789abcde{name}\npid={pid}"),
                  "0123456789abcdeОкно\r\npid=4294967295\r\n".as_bytes());
            check(format_args!(""), b"\r\n");
            check(format_args!("0123456789abcd"), b"0123456789abcd\r\n");
            check(format_args!("0123456789abcde"), b"0123456789abcde\r\n");
        }

        #[test]
        fn record_drains_partial_output_if_a_formatter_returns_an_error() {
            struct Failing;
            impl fmt::Display for Failing {
                fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                    out.write_str("fragment")?;
                    Err(fmt::Error)
                }
            }
            let mut calls = 0;
            let mut tx = Transmission {
                limit: 16, room: 0,
                send: |poll: bool, bytes: &[u8]| {
                    assert!(poll);
                    assert_eq!(bytes, b"name:fragment\r\n");
                    calls += 1;
                },
            };
            tx.record(format_args!("name:{} omitted", Failing));
            assert_eq!(calls, 1);
        }

        #[test]
        fn formatter_fragments_send_immediately_and_share_the_poll_budget_on_error() {
            use core::cell::Cell;

            struct Failing<'a>(&'a Cell<usize>);
            impl fmt::Display for Failing<'_> {
                fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                    out.write_str("0123456789ab")?;
                    assert_eq!(self.0.get(), 1);
                    out.write_str("cdefghi")?;
                    assert_eq!(self.0.get(), 3);
                    Err(fmt::Error)
                }
            }

            let expected: &[(bool, &[u8])] = &[
                (true, b"0123456789ab"), (false, b"cdef"),
                (true, b"ghi"), (false, b"\r\n"),
            ];
            let count = Cell::new(0);
            let mut tx = Transmission {
                limit: 16, room: 0,
                send: |poll, bytes: &[u8]| {
                    assert_eq!((poll, bytes), expected[count.get()]);
                    count.set(count.get() + 1);
                },
            };
            tx.line(format_args!("{}", Failing(&count)));
            assert_eq!(count.get(), expected.len());
        }
    }
}

pub mod io {
    use core::arch::asm;
    use core::marker::PhantomData;

    pub trait PortValue: Copy {
        unsafe fn read(port: u16) -> Self;
        unsafe fn write(port: u16, value: Self);
    }

    impl PortValue for u8 {
        unsafe fn read(port: u16) -> Self {
            let value: u8;
            unsafe {
                asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags));
            }
            value
        }

        unsafe fn write(port: u16, value: Self) {
            unsafe {
                asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
            }
        }
    }

    impl PortValue for u16 {
        unsafe fn read(port: u16) -> Self {
            let value: u16;
            unsafe {
                asm!("in ax, dx", in("dx") port, out("ax") value, options(nomem, nostack, preserves_flags));
            }
            value
        }

        unsafe fn write(port: u16, value: Self) {
            unsafe {
                asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags));
            }
        }
    }

    impl PortValue for u32 {
        unsafe fn read(port: u16) -> Self {
            let value: u32;
            unsafe {
                asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack, preserves_flags));
            }
            value
        }

        unsafe fn write(port: u16, value: Self) {
            unsafe {
                asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags));
            }
        }
    }

    pub struct Port<T: PortValue> {
        port: u16,
        _marker: PhantomData<T>,
    }

    impl<T: PortValue> Port<T> {
        pub const fn new(port: u16) -> Self {
            Self {
                port,
                _marker: PhantomData,
            }
        }

        pub unsafe fn read(&mut self) -> T {
            unsafe { T::read(self.port) }
        }

        pub unsafe fn write(&mut self, value: T) {
            unsafe { T::write(self.port, value) }
        }
    }
}

pub mod msr {
    use core::arch::asm;

    pub unsafe fn read(msr: u32) -> u64 {
        let low: u32;
        let high: u32;
        unsafe {
            asm!(
                "rdmsr",
                in("ecx") msr,
                out("eax") low,
                out("edx") high,
                options(nomem, nostack, preserves_flags)
            );
        }
        ((high as u64) << 32) | low as u64
    }

    pub unsafe fn write(msr: u32, value: u64) {
        let low = value as u32;
        let high = (value >> 32) as u32;
        unsafe {
            asm!(
                "wrmsr",
                in("ecx") msr,
                in("eax") low,
                in("edx") high,
                options(nomem, nostack, preserves_flags)
            );
        }
    }
}

pub mod tables {
    use core::arch::asm;

    #[derive(Debug, Copy, Clone)]
    #[repr(C, packed)]
    pub struct DescriptorTablePointer {
        pub limit: u16,
        pub base: u64,
    }

    pub unsafe fn load_idt(pointer: &DescriptorTablePointer) {
        unsafe {
            asm!("lidt [{}]", in(reg) pointer, options(readonly, nostack, preserves_flags));
        }
    }
}
