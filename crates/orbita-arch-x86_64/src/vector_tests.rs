//! Execute the actual gate macros on the host without installing a gate
//! or changing the system's published AVX mode.
extern crate std;

use crate::{cpu::VECTOR_BYTES, syscall::ResumeFrame};
use core::{
    mem::offset_of,
    sync::atomic::{AtomicU8, Ordering},
};

type Lanes = [[u8; 32]; 16];

#[repr(C, align(16))]
struct Probe {
    input: Lanes,
    saved: ResumeFrame,
    after_save: Lanes,
    clean: ResumeFrame,
    restored: Lanes,
    control: [u32; 6],
}

static TEST_AVX: AtomicU8 = AtomicU8::new(0);

// SysV RDI points to the probe. The scratch area at RSP holds the host
// thread's state while the macros process a distinct pattern per lane.
// MOVDQU and VMOVDQU load and verify the registers independently of the
// split low/high format. No CPUID or compiler-generated code intervenes.
vector_asm!(
    with TEST_AVX,
    r#"
    .section .text
    .global orbita_vector_probe
orbita_vector_probe:
    sub rsp, {scratch}
    orb_save_vectors rsp, 0
    orb_kernel_fp_env
    fldcw [rdi + {control}]
    ldmxcsr [rdi + {control} + 4]
    mov eax, 0x1234
    cmp byte ptr [rip + {avx}], 0
    je 2f
    .irp idx,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
        vmovdqu ymm\idx, [rdi + 32 * \idx]
    .endr
    jmp 3f
2:
    .irp idx,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
        movdqu xmm\idx, [rdi + 32 * \idx]
    .endr
3:
    orb_save_vectors rdi, {save}
    cmp byte ptr [rip + {avx}], 0
    je 4f
    .irp idx,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
        vmovdqu [rdi + {after_save} + 32 * \idx], ymm\idx
    .endr
4:
    orb_kernel_fp_env
    fnstcw [rdi + {control} + 8]
    stmxcsr [rdi + {control} + 12]
    orb_restore_vectors rip, {clean}
    orb_save_vectors rdi, {blank}
    orb_restore_vectors rdi, {save}
    fnstcw [rdi + {control} + 16]
    stmxcsr [rdi + {control} + 20]
    cmp byte ptr [rip + {avx}], 0
    je 5f
    .irp idx,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
        vmovdqu [rdi + {out} + 32 * \idx], ymm\idx
    .endr
    vzeroupper
    jmp 6f
5:
    .irp idx,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
        movdqu [rdi + {out} + 32 * \idx], xmm\idx
    .endr
6:
    orb_restore_vectors rsp, 0
    add rsp, {scratch}
    ret
    "#,
    scratch = const VECTOR_BYTES + 8,
    control = const offset_of!(Probe, control),
    save = const offset_of!(Probe, saved) + offset_of!(ResumeFrame, fpu),
    after_save = const offset_of!(Probe, after_save),
    blank = const offset_of!(Probe, clean) + offset_of!(ResumeFrame, fpu),
    out = const offset_of!(Probe, restored),
);

unsafe extern "sysv64" {
    fn orbita_vector_probe(state: *mut Probe) -> u32;
}

#[test]
fn all_lanes_survive_the_gate_and_fresh_entries_start_clean() {
    for avx in [false, true] {
        if avx && !std::is_x86_feature_detected!("avx") {
            continue;
        }
        TEST_AVX.store(u8::from(avx), Ordering::Release);
        let mut probe = Probe {
            input: core::array::from_fn(|reg| {
                core::array::from_fn(|byte| (reg * 11 + byte + 1) as u8)
            }),
            saved: ResumeFrame::zeroed(),
            after_save: [[0xff; 32]; 16],
            clean: ResumeFrame::zeroed(),
            restored: [[0; 32]; 16],
            control: [0x077f, 0x3f80, 0, 0, 0, 0],
        };
        // SAFETY: AVX instructions are gated by the host's usable feature
        // set. The probe is aligned and this test alone writes TEST_AVX.
        assert_eq!(unsafe { orbita_vector_probe(&mut probe) }, 0x1234);
        assert_eq!(probe.control, [0x077f, 0x3f80, 0x037f, 0x1f80, 0x077f, 0x3f80]);
        assert_eq!(&probe.clean.fpu[160..416], &[0; 256]);
        assert_eq!(probe.clean.ymm_hi, [0; 256]);
        for (i, lane) in probe.input.iter().enumerate() {
            let lo = 160 + i * 16;
            assert_eq!(&probe.saved.fpu[lo..lo + 16], &lane[..16]);
            assert_eq!(&probe.restored[i][..16], &lane[..16]);
            let hi = i * 16;
            if avx {
                assert_eq!(&probe.saved.ymm_hi[hi..hi + 16], &lane[16..]);
                assert_eq!(&probe.after_save[i][..16], &lane[..16]);
                assert_eq!(&probe.after_save[i][16..], &[0; 16]);
                assert_eq!(&probe.restored[i], lane);
            } else {
                assert_eq!(&probe.saved.ymm_hi[hi..hi + 16], &[0; 16]);
            }
        }
    }
}
