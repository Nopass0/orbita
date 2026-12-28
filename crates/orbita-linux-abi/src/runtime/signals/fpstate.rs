//! Linux x86-64 signal fpregs. Decode into the separate architectural
//! register fields. User-supplied XSAVE control words never reach the CPU.
use super::{Memory, Registers, Result};

const FX_SIZE: usize = 512;
const YMM_OFFSET: usize = FX_SIZE + 64;
const XSTATE_SIZE: usize = YMM_OFFSET + 256;
const EXTENDED_SIZE: usize = XSTATE_SIZE + 4;
const MAGIC1: u32 = 0x4650_5853;
const MAGIC2: u32 = 0x4650_5845;
const X87: u64 = 1;
const SSE: u64 = 2;
const YMM: u64 = 4;
const FEATURES: u64 = X87 | SSE | YMM;

// Leave siginfo naturally aligned after the four-byte trailer.
pub(super) const fn space(avx: bool) -> usize {
    if avx {
        EXTENDED_SIZE.next_multiple_of(8)
    } else {
        FX_SIZE
    }
}

// _fpx_sw_bytes describes the supported standard layout. The handler
// can independently clear components in the XSAVE header's XSTATE_BV.
fn sw_bytes() -> [u8; 48] {
    let mut sw = [0; 48];
    sw[..4].copy_from_slice(&MAGIC1.to_le_bytes());
    sw[4..8].copy_from_slice(&(EXTENDED_SIZE as u32).to_le_bytes());
    sw[8..16].copy_from_slice(&FEATURES.to_le_bytes());
    sw[16..20].copy_from_slice(&(XSTATE_SIZE as u32).to_le_bytes());
    sw
}

// Copy only defined fields into a fresh frame or an initialized context.
// FXSAVE leaves padding and software-reserved bytes untouched.
fn copy_fx(dst: &mut [u8], src: &[u8], present: u64) {
    if present & X87 != 0 {
        dst[..5].copy_from_slice(&src[..5]);
        dst[6..24].copy_from_slice(&src[6..24]);
        dst[7] &= 7; // 11-bit x87 opcode
        for offset in (32..160).step_by(16) {
            dst[offset..offset + 10].copy_from_slice(&src[offset..offset + 10]);
        }
    }
    if present & (SSE | YMM) != 0 {
        dst[24..32].copy_from_slice(&src[24..32]);
    }
    if present & SSE != 0 {
        dst[160..416].copy_from_slice(&src[160..416]);
    }
}

pub(super) fn save(frame: &mut [u8], regs: &Registers, avx: bool) {
    copy_fx(frame, &regs.fpu, X87 | SSE);
    if avx {
        frame[464..FX_SIZE].copy_from_slice(&sw_bytes());
        frame[FX_SIZE..FX_SIZE + 8].copy_from_slice(&FEATURES.to_le_bytes());
        frame[YMM_OFFSET..XSTATE_SIZE].copy_from_slice(&regs.ymm_hi);
        frame[XSTATE_SIZE..EXTENDED_SIZE].copy_from_slice(&MAGIC2.to_le_bytes());
    }
}

pub(super) fn reset(regs: &mut Registers) {
    regs.fpu = Registers::default().fpu;
    regs.ymm_hi.fill(0);
}

pub(super) fn restore(vm: &Memory, addr: u64, regs: &mut Registers, avx: bool) -> Result<()> {
    reset(regs);
    if addr == 0 {
        return Ok(());
    }
    if !addr.is_multiple_of(16) {
        return Err(14);
    }
    // As on Linux, the pointed-to image determines the format. A handler
    // may substitute a legacy buffer without updating uc_flags. Never
    // probe beyond its 512 bytes or inherit upper lanes from the handler.
    let mut frame = [0; EXTENDED_SIZE];
    vm.copy_out(addr, &mut frame[..FX_SIZE])?;
    let present = if frame[464..468] == [0; 4] {
        X87 | SSE
    } else {
        if !avx || !addr.is_multiple_of(64) || frame[464..FX_SIZE] != sw_bytes() {
            return Err(14);
        }
        vm.copy_out(addr + FX_SIZE as u64, &mut frame[FX_SIZE..])?;
        let bits = u64::from_le_bytes(frame[FX_SIZE..FX_SIZE + 8].try_into().unwrap());
        if bits & !FEATURES != 0
            || frame[FX_SIZE + 8..YMM_OFFSET] != [0; 56] // XCOMP_BV and reserved
            || frame[XSTATE_SIZE..] != MAGIC2.to_le_bytes()
        {
            return Err(14);
        }
        bits
    };
    copy_fx(&mut regs.fpu, &frame, present);
    // The high half of MXCSR is reserved. Registers::sanitize also
    // enforces the runtime's mask independently of the user MXCSR_MASK.
    if regs.fpu[26..28] != [0; 2] {
        return Err(14);
    }
    if present & YMM != 0 {
        regs.ymm_hi.copy_from_slice(&frame[YMM_OFFSET..XSTATE_SIZE]);
    }
    Ok(())
}
