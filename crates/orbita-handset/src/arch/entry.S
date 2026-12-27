// AArch64 Image protocol v3.17+. text_offset 0x80000, 4 KiB pages,
// little endian and a fixed physical address. Only the QEMU virt board.
.section .text.head,"ax"
.balign 8
.global _start
.type _start, %function
_start:
    b boot
    .long 0
    .quad 0x80000
    .quad __image_size
    .quad 2
    .quad 0,0,0
    .ascii "ARM\x64"
    .long 0

boot:
    msr daifset, #0xf
    mrs x9, CurrentEL
    cmp x9, #4
    b.ne park
    mrs x9, mpidr_el1
    tst x9, #0xff
    b.ne park
    mov x19, x0
    msr spsel, #1
    ldr x1, =__stack_top
    mov sp, x1
    ldr x1, =vectors
    msr vbar_el1, x1
    mov x1, #(3 << 20)
    msr cpacr_el1, x1
    isb
    ldr x1, =__zero
    ldr x2, =__zero_end
1:  cmp x1, x2
    b.hs 2f
    stp xzr, xzr, [x1], #16
    b 1b
2:
    // Identity map. Device-nGnRE for MMIO below 1 GiB. Normal cacheable,
    // inner-shareable RAM above that boundary. The only executable RAM
    // starts at 0x40000000 and ends at the .rodata boundary.
    ldr x1, =__l1
    ldr x2, =__l2
    ldr x3, =0x0060000000000405
    str x3, [x1]
    orr x3, x2, #3
    str x3, [x1, #8]
    ldr x3, =0x40000000
    ldr x4, =__ro
    ldr x5, =__rw
    ldr x6, =__guard
    ldr x7, =0x0040000000000781
    ldr x8, =0x0060000000000781
    ldr x9, =0x0060000000000701
    mov x10, #512
3:  cmp x3, x4
    csel x11, x7, x8, lo
    cmp x3, x5
    csel x11, x11, x9, lo
    orr x11, x11, x3
    cmp x3, x6
    b.ne 4f
    mov x11, xzr
    ldr x12, =__main_guard
    cmp x6, x12
    b.hs 4f
    add x6, x6, #0x400, lsl #12
4:  str x11, [x2], #8
    add x3, x3, #0x200000
    subs x10, x10, #1
    b.ne 3b
    bl enable_map
    mov x0, x19
    bl arm_main
    b park

// Only PSCI may enter here. The firmware context is a validated MPIDR
// affinity, not a pointer. Never clear BSS or change the primary's tables.
.global secondary_entry
.type secondary_entry, %function
secondary_entry:
    msr daifset, #0xf
    mrs x9, CurrentEL
    cmp x9, #4
    b.ne park
    mrs x19, mpidr_el1
    and x19, x19, #0xff
    cmp x19, x0
    b.ne park
    cbz x19, park
    cmp x19, #3
    b.hi park
    msr spsel, #1
    ldr x1, =__guard
    add x1, x1, x19, lsl #22
    mov sp, x1
    ldr x1, =vectors
    msr vbar_el1, x1
    mov x1, #(3 << 20)
    msr cpacr_el1, x1
    isb
    ldr x1, =__l1
    bl enable_map
    mov x0, x19
    bl arm_worker
    b park

enable_map:
    dsb sy
    mov x2, #0x04ff
    msr mair_el1, x2
    // T0SZ=25, IRGN/ORGN=WBWA, SH0=Inner, TG0=4K, EPD1=1.
    ldr x2, =0x00803519
    msr tcr_el1, x2
    msr ttbr0_el1, x1
    isb
    tlbi vmalle1
    dsb sy
    ic iallu
    dsb sy
    isb
    mrs x1, sctlr_el1
    orr x1, x1, #1
    orr x1, x1, #4
    orr x1, x1, #0x1000
    msr sctlr_el1, x1
    isb
    ret
park:
    wfi
    b park
.ltorg

.section .text.vectors,"ax"
.balign 2048
vectors:
.rept 8
    b fault
    .balign 128
.endr
    // Lower AArch64 synchronous exception. Keep every other slot fatal.
    b arm_activity_sync
    .balign 128
.rept 7
    b fault
    .balign 128
.endr
fault:
    msr daifset, #0xf
    mrs x10, mpidr_el1
    and x10, x10, #0xff
    cmp x10, #3
    b.hi park
    ldr x9, =__guard
    add x9, x9, x10, lsl #22
    cbnz x10, 5f
    ldr x9, =__stack_top
5:  mov sp, x9
    mrs x0, esr_el1
    mrs x1, elr_el1
    mrs x2, far_el1
    bl arm_fault
    b park
.ltorg
