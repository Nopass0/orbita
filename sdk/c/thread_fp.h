/* Shared by the C11 switch and Rust's asynchronous timer upcall. */
#ifndef ORBITA_THREAD_FP_H
#define ORBITA_THREAD_FP_H

typedef struct {
    _Alignas(16) unsigned char fx[512];
    unsigned char ymm_hi[16][16];
} orb_fp_state;

_Static_assert(sizeof(orb_fp_state) == 768, "timer scratch frame size");

void orb_thread_init(void);

/* The cached flag is set before timer registration. The upper lanes use AVX1
 * memory operands, so both stack and heap frames keep FXSAVE's 16-byte alignment. */
#define ORB_SAVE_FP(base) \
    "  fxsave64 (" base ")\n" \
    "  cmpb $0, orb_thread_avx(%rip)\n" \
    "  je 1f\n" \
    "  .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15\n" \
    "    vextractf128 $1, %ymm\\reg, 512+16*\\reg(" base ")\n" \
    "  .endr\n" \
    "  vzeroupper\n" \
    "1:\n"

#define ORB_RESTORE_FP(base) \
    "  fxrstor64 (" base ")\n" \
    "  cmpb $0, orb_thread_avx(%rip)\n" \
    "  je 1f\n" \
    "  .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15\n" \
    "    vinsertf128 $1, 512+16*\\reg(" base "), %ymm\\reg, %ymm\\reg\n" \
    "  .endr\n" \
    "1:\n"

#endif
