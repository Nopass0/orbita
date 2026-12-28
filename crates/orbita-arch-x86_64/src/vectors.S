# Each transition uses the same two contiguous areas. FXSAVE64 owns
# bytes 0..511. Bytes 512..767 contain only the high half of YMM0..15.
# These macros need no scratch GPR or stack. In particular, SYSCALL
# can use them before changing a user-controlled RSP. A nonempty segment
# argument selects the AP's private SWAPGS save area.
.macro orb_save_vectors base, offset, segment
    cmp byte ptr [rip + {avx}], 0
    je 91f
    .irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
        vextractf128 \segment[\base + \offset + 512 + 16 * \n], ymm\n, 1
    .endr
    vzeroupper
91:
    fxsave64 \segment[\base + \offset]
.endm

.macro orb_restore_vectors base, offset, segment
    fxrstor64 \segment[\base + \offset]
    cmp byte ptr [rip + {avx}], 0
    je 92f
    .irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
        vinsertf128 ymm\n, ymm\n, \segment[\base + \offset + 512 + 16 * \n], 1
    .endr
92:
.endm

# Never let a process choose the kernel's rounding or exception masks.
.macro orb_kernel_fp_env
    fninit
    ldmxcsr [rip + {clean} + 24]
.endm
