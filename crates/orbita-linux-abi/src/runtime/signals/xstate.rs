//! Exercise both guest formats independently of the host's XCR0.
use super::*;
use crate::store::Store;

const FPREGS: u64 = 40 + 23 * 8; // from the start of ucontext

fn setup(m: &mut Machine, avx: bool) -> (u64, Registers) {
    m.avx = avx;
    let p = m.vm.allocate(0x4000, 4096, 3).unwrap();
    m.dispositions[9] = Action {
        handler: p + 64,
        restorer: p + 128,
        flags: NODEFER | ONSTACK,
        mask: 1,
    };
    let mut regs = Registers {
        rip: p + 256,
        rsp: p + 0x3000,
        ymm_hi: core::array::from_fn(|i| i as u8),
        ..Default::default()
    };
    regs.fpu[160..416].fill(0x11);
    (p, regs)
}

fn raise(m: &mut Machine, r: &mut Registers) -> Result<()> {
    m.local.queue(1 << 9);
    m.deliver(r)
}

fn sigreturn(m: &mut Machine, r: &mut Registers) -> Result<u64> {
    r.rsp += 8;
    r.rax = 15;
    m.signal_call(r, [0; 6])
}

#[test]
fn aligned_frames_keep_siginfo_red_zone_and_user_edits_in_both_formats() {
    for avx in [false, true] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let (_, mut orig) = setup(&mut m, avx);
        orig.fpu[42..48].fill(0xaa);
        orig.fpu[416..].fill(0xaa);
        for skew in 0..64 {
            let mut r = orig;
            r.rsp -= skew;
            let red = r.rsp - 128;
            m.vm.write(red, &[0xcc; 128]).unwrap();
            raise(&mut m, &mut r).unwrap();
            let fp = m.vm.word(r.rdx + FPREGS).unwrap();
            assert_eq!((r.rsp % 16, fp % 64, r.rsi % 8), (8, 0, 0));
            assert_eq!((r.rdx, fp), (r.rsp + 8, r.rsp + 440));
            assert_eq!(m.vm.word(r.rdx), Ok(u64::from(avx)));
            assert_eq!(m.vm.word(r.rsi), Ok(10));
            assert!(r.rsi + 128 <= red);
            assert_eq!(m.vm.read(red, 128).unwrap(), [0xcc; 128]);
            assert_eq!(m.vm.read(fp + 42, 6).unwrap(), [0; 6]);
            assert_eq!(m.vm.read(fp + 416, 48).unwrap(), [0; 48]);
            assert_eq!(m.vm.read(fp + 160, 256).unwrap(), [0x11; 256]);
            assert_eq!(r.fpu, Registers::default().fpu);
            assert_eq!(r.ymm_hi, [0; 256]);
            let mut upper = [0; 256];
            if avx {
                assert_eq!(m.vm.word(fp + 464), Ok((836 << 32) | 0x4650_5853));
                assert_eq!(m.vm.word(fp + 472), Ok(7));
                assert_eq!(m.vm.word(fp + 480), Ok(832));
                assert_eq!(m.vm.word(fp + 512), Ok(7));
                assert_eq!(m.vm.read(fp + 520, 56).unwrap(), [0; 56]);
                assert_eq!(m.vm.read(fp + 576, 256).unwrap(), orig.ymm_hi);
                assert_eq!(m.vm.word(fp + 832), Ok(0x4650_5845));
                assert_eq!(r.rsi, r.rsp + 1280);
                upper = orig.ymm_hi;
                upper[240..].fill(0x33);
                m.vm.write(fp + 576 + 240, &[0x33; 16]).unwrap();
            } else {
                assert_eq!(r.rsi, r.rsp + 952);
                assert_eq!(m.vm.read(fp + 464, 48).unwrap(), [0; 48]);
            }
            m.vm.write(fp + 400, &[0x22; 16]).unwrap();
            m.vm.put(r.rdx + 40 + 13 * 8, 42).unwrap();
            r.ymm_hi.fill(0xff);
            assert_eq!(sigreturn(&mut m, &mut r), Ok(42));
            assert_eq!((r.rip, r.rsp), (orig.rip, red + 128));
            assert_eq!(&r.fpu[400..416], &[0x22; 16]);
            assert_eq!(&r.fpu[416..], &[0; 96]);
            assert_eq!(r.ymm_hi, upper);
        }
    }
}

#[test]
fn writing_the_entire_libc_sigset_preserves_fpregs_in_both_formats() {
    for avx in [false, true] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let (_, mut r) = setup(&mut m, avx);
        m.local.mask = 1 << 63;
        r.fpu[0] = 0x7e;
        if !avx {
            r.ymm_hi.fill(0);
        }
        let orig = r;
        raise(&mut m, &mut r).unwrap();
        let mask = r.rdx + 296;
        let fp = m.vm.word(r.rdx + FPREGS).unwrap();
        assert_eq!(mask, r.rsp + 304);
        assert_eq!(m.vm.word(mask), Ok(1 << 63));
        assert_eq!(m.vm.read(mask + 8, 120).unwrap(), [0; 120]);
        assert!(mask + 128 <= fp);
        let size = if avx { 836 } else { 512 };
        let image = m.vm.read(fp, size).unwrap();
        m.vm.write(mask, &[0xff; 128]).unwrap();
        assert_eq!(m.vm.read(fp, size).unwrap(), image);
        assert_eq!(m.vm.word(r.rsi), Ok(10));
        assert_eq!(sigreturn(&mut m, &mut r), Ok(0));
        assert_eq!(m.local.mask, !IMMUTABLE);
        assert_eq!(r.fpu, orig.fpu);
        assert_eq!(r.ymm_hi, orig.ymm_hi);
    }
}

#[test]
fn nested_handlers_restore_their_own_vectors_and_respect_altstack_bounds() {
    for flags in [0, AUTO] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let (p, mut r) = setup(&mut m, true);
        let orig = r;
        m.local.alt = Alt {
            base: p + 4096,
            size: 4096,
            flags,
        };
        raise(&mut m, &mut r).unwrap();
        assert_eq!(m.local.alt.size == 0, flags == AUTO);
        let outer = r.rsp;
        assert!((p + 4096..p + 8192).contains(&outer));
        m.vm.write(outer - 128, &[0xad; 128]).unwrap();
        r.ymm_hi.fill(0x44);
        raise(&mut m, &mut r).unwrap();
        assert!(r.rsi + 128 <= outer - 128);
        assert_eq!(m.vm.read(outer - 128, 128).unwrap(), [0xad; 128]);
        assert_eq!(r.ymm_hi, [0; 256]);
        // A third frame would spill into writable memory below the stack.
        r.ymm_hi.fill(0x55);
        let before = m.vm.read(p, 8192).unwrap();
        assert_eq!(raise(&mut m, &mut r), Err(14));
        assert_eq!(m.vm.read(p, 8192).unwrap(), before);
        assert_eq!(r.ymm_hi, [0x55; 256]);
        assert_eq!(sigreturn(&mut m, &mut r), Ok(0));
        assert_eq!(r.rsp, outer);
        assert_eq!(r.ymm_hi, [0x44; 256]);
        assert_eq!(sigreturn(&mut m, &mut r), Ok(0));
        assert_eq!(r.rsp, orig.rsp);
        assert_eq!(r.ymm_hi, orig.ymm_hi);
        assert_eq!(m.local.alt.size, 4096);
    }
}

#[test]
fn avx_frame_fits_the_minimum_altstack_and_checks_every_page_before_writing() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let (p, mut r) = setup(&mut m, true);
    // Straddle a page boundary, with maximum padding above siginfo.
    let base = p + 0x1a47;
    m.vm.put(p, base).unwrap();
    m.vm.put(p + 16, 2047).unwrap();
    r.rax = 131;
    assert_eq!(m.signal_call(&mut r, [p, 0, 0, 0, 0, 0]), Err(12));
    m.vm.put(p + 16, 2048).unwrap();
    assert_eq!(m.signal_call(&mut r, [p, 0, 0, 0, 0, 0]), Ok(0));
    m.vm.write(base, &[0xcc; 2048]).unwrap();
    m.vm.protect(p + 0x2000, 4096, 1).unwrap();
    assert_eq!(raise(&mut m, &mut r), Err(14));
    assert_eq!(m.vm.read(base, 2048).unwrap(), [0xcc; 2048]);
    assert!(m.local.frames.is_empty());
    m.vm.protect(p + 0x2000, 4096, 3).unwrap();
    raise(&mut m, &mut r).unwrap();
    assert!(r.rsp - 128 >= base);
    assert_eq!(r.rsi + 128 + 63, base + 2048);
    assert_eq!(sigreturn(&mut m, &mut r), Ok(131));
}

#[test]
fn missing_components_null_and_legacy_buffers_restore_initial_state() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let (p, mut orig) = setup(&mut m, true);
    orig.fpu[0] = 0x7e;
    for present in 0..=7 {
        let mut r = orig;
        raise(&mut m, &mut r).unwrap();
        let fp = m.vm.word(r.rdx + FPREGS).unwrap();
        m.vm.put(fp + 512, present).unwrap();
        r.ymm_hi.fill(0xff);
        assert_eq!(sigreturn(&mut m, &mut r), Ok(0));
        assert_eq!(r.fpu[0], if present & 1 != 0 { 0x7e } else { 0x7f });
        assert_eq!(r.fpu[160], if present & 2 != 0 { 0x11 } else { 0 });
        let upper = if present & 4 != 0 { orig.ymm_hi } else { [0; 256] };
        assert_eq!(r.ymm_hi, upper);
    }
    // Exactly 512 accessible bytes at the end of a mapping.
    let legacy = p + 0x4000 - 512;
    m.vm.write(legacy, &orig.fpu).unwrap();
    for ptr in [legacy, 0] {
        let mut r = orig;
        raise(&mut m, &mut r).unwrap();
        m.vm.put(r.rdx + FPREGS, ptr).unwrap();
        r.ymm_hi.fill(0xff);
        r.fpu[160] = 0x55;
        assert_eq!(sigreturn(&mut m, &mut r), Ok(0));
        assert_eq!(r.ymm_hi, [0; 256]);
        let init = Registers::default().fpu;
        assert_eq!(r.fpu, if ptr == 0 { init } else { orig.fpu });
    }
}

#[test]
fn invalid_or_truncated_xstate_cannot_commit_a_partial_sigreturn() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let (p, mut r) = setup(&mut m, true);
    let orig = r;
    raise(&mut m, &mut r).unwrap();
    let ptr = r.rdx + FPREGS;
    let fp = m.vm.word(ptr).unwrap();
    let image = m.vm.read(fp, 836).unwrap();
    r.ymm_hi.fill(0x88);
    r.rsp += 8;
    r.rax = 15;
    let reject = |m: &mut Machine, r: &mut Registers| {
        let handler = *r;
        assert_eq!(m.signal_call(r, [0; 6]), Err(14));
        assert_eq!((m.local.mask, m.local.frames.len()), (1, 1));
        assert_eq!((r.rip, r.rsp), (handler.rip, handler.rsp));
        assert_eq!(r.fpu, handler.fpu);
        assert_eq!(r.ymm_hi, handler.ymm_hi);
    };
    // MXCSR, magic1, sizes, software and XSAVE feature masks, compact
    // format, reserved header bytes and magic2.
    for i in [27, 464, 468, 472, 480, 484, 512, 527, 575, 832] {
        m.vm.write(fp + i as u64, &[image[i] ^ 0x80]).unwrap();
        reject(&mut m, &mut r);
        m.vm.write(fp + i as u64, &[image[i]]).unwrap();
    }
    m.avx = false;
    reject(&mut m, &mut r);
    m.avx = true;
    let truncated = p + 0x4000 - 832;
    m.vm.write(truncated, &image[..832]).unwrap();
    m.vm.write(p + 16, &image).unwrap();
    for addr in [p + 16, p + 1, truncated, u64::MAX - 15] {
        m.vm.put(ptr, addr).unwrap();
        reject(&mut m, &mut r);
    }
    m.vm.put(ptr, fp).unwrap();
    assert_eq!(m.signal_call(&mut r, [0; 6]), Ok(0));
    assert_eq!(r.ymm_hi, orig.ymm_hi);
}

#[test]
fn fork_in_handler_copies_live_vectors_and_the_interrupted_frame() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let (_, mut r) = setup(&mut m, true);
    let orig = r;
    raise(&mut m, &mut r).unwrap();
    let fp = m.vm.word(r.rdx + FPREGS).unwrap();
    r.ymm_hi.fill(0x44);
    let child = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(r.ymm_hi, [0x44; 256]);
    m.vm.write(fp + 576, &[0x55; 256]).unwrap();
    assert_eq!(sigreturn(&mut m, &mut r), Ok(0));
    assert_eq!(r.ymm_hi, [0x55; 256]);
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(r.ymm_hi, [0x44; 256]);
    assert_eq!(sigreturn(&mut m, &mut r), Ok(0));
    assert_eq!(r.ymm_hi, orig.ymm_hi);
}
