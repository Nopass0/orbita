// One verified activity continuation. Kernel context lives entirely on
// SP_EL1. The input supplies a TTBR0, an RX address, the user slot address,
// a metered operation count and a kernel-only pointer to a Reply.
.section .text.activity,"ax"
.balign 16
.global arm_activity
.type arm_activity, %function
arm_activity:
    mrs x7, daif
    msr daifset, #0xf
    stp x29, x30, [sp, #-224]!
    stp x19, x20, [sp, #16]
    stp x21, x22, [sp, #32]
    stp x23, x24, [sp, #48]
    stp x25, x26, [sp, #64]
    stp x27, x28, [sp, #80]
    stp x18, x4, [sp, #96]
    mrs x6, ttbr0_el1
    stp x6, x7, [sp, #112]
    mrs x6, fpcr
    mrs x7, fpsr
    stp x6, x7, [sp, #128]
    mrs x6, sp_el0
    mov x7, #0x4f41
    stp x6, x7, [sp, #144]
    stp d8, d9, [sp, #160]
    stp d10, d11, [sp, #176]
    stp d12, d13, [sp, #192]
    stp d14, d15, [sp, #208]

    dsb ish
    msr ttbr0_el1, x0
    isb
    tlbi vmalle1
    dsb ish
    isb
    msr elr_el1, x1
    mov x6, #0x3c0 // EL0t. Do not let a user callback inherit EL1 flags.
    msr spsr_el1, x6
    msr sp_el0, xzr
    msr fpcr, xzr
    msr fpsr, xzr

    mov x0, x2
    mov w8, w3
    mov w9, #-1
    .irp n,1,2,3,4,5,6,7,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
        mov x\n, xzr
    .endr
    .irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
        movi v\n\().16b, #0
    .endr
    eret

// Only vector 8 (synchronous exception from lower AArch64) enters
// here. Never use SP_EL0, a user pointer or an EL0 return address.
.balign 16
arm_activity_sync:
    msr daifset, #0xf
    mrs x6, spsr_el1
    tst x6, #31
    b.ne fault
    mrs x6, mpidr_el1
    tst x6, #0xff
    b.ne fault
    ldr x7, [sp, #152]
    mov x6, #0x4f41
    cmp x6, x7
    b.ne fault

    mrs x1, elr_el1
    mrs x2, esr_el1
    mrs x3, far_el1
    ldp x6, x7, [sp, #112]
    dsb ish
    msr ttbr0_el1, x6
    isb
    tlbi vmalle1
    dsb ish
    isb
    ldp x18, x4, [sp, #96]
    stp x1, x10, [x4]
    stp x8, x2, [x4, #16]
    str x3, [x4, #32]

    ldp x5, x6, [sp, #128]
    msr fpcr, x5
    msr fpsr, x6
    ldr x5, [sp, #144]
    msr sp_el0, x5
    str xzr, [sp, #152]
    ldp d8, d9, [sp, #160]
    ldp d10, d11, [sp, #176]
    ldp d12, d13, [sp, #192]
    ldp d14, d15, [sp, #208]
    ldp x19, x20, [sp, #16]
    ldp x21, x22, [sp, #32]
    ldp x23, x24, [sp, #48]
    ldp x25, x26, [sp, #64]
    ldp x27, x28, [sp, #80]
    ldp x29, x30, [sp], #224
    msr daif, x7
    ret
.size arm_activity, .-arm_activity
