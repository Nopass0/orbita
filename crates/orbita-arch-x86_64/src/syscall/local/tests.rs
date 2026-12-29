use super::*;

fn sample(seed: u64) -> ResumeFrame {
    let mut f = ResumeFrame::zeroed();
    f.cr3 = 0x23000;
    f.rax = 228;
    f.rbx = seed;
    f.rip = 0x4000;
    f.rsp = 0x8000;
    f.rdi = 1;
    f.rsi = 0x7000;
    f.rdx = 50;
    f.rflags = u64::MAX;
    f.fpu.fill(0xff);
    f.ymm_hi.fill(0xad);
    f
}

fn bytes(f: &ResumeFrame) -> &[u8] {
    const _: () = assert!(CAPTURE == 20 * 8 + 512 + 256);
    // SAFETY: all 20 integers and both byte arrays are initialized.
    // No padding is possible at the checked total size.
    unsafe { core::slice::from_raw_parts(ptr::from_ref(f).cast::<u8>(), CAPTURE) }
}

fn gate(base: usize, level: usize) -> Gate {
    let next = base + level * STRIDE;
    Gate {
        flags: 2,
        active: true,
        kernel: 0,
        finished: 0,
        pending: 0,
        next,
        last: next - CAPTURE,
    }
}

#[test]
fn accepts_only_the_exact_current_bsp_context_without_a_pending_switch() {
    let base = 0x20_000;
    for level in 1..=DEPTH {
        let good = gate(base, level);
        assert_eq!(good.select(base), Some(level - 1));
        for invalid in [
            Gate {
                flags: IF | 2,
                ..good
            },
            Gate {
                active: false,
                ..good
            },
            Gate {
                finished: 1,
                ..good
            },
            Gate { kernel: 1, ..good },
            Gate { pending: 1, ..good },
            Gate {
                last: good.last - STRIDE,
                ..good
            },
            Gate {
                last: good.last + STRIDE,
                ..good
            },
            Gate {
                last: good.last + 1,
                ..good
            },
            Gate {
                last: usize::MAX,
                ..good
            },
            Gate {
                next: good.next - 16,
                last: good.last - 16,
                ..good
            },
            Gate {
                next: usize::MAX,
                ..good
            },
            gate(base, 0),
            gate(base, DEPTH + 1),
        ] {
            assert_eq!(invalid.select(base), None);
        }
    }
}

#[test]
fn refusals_do_not_consume_a_second_reply_or_touch_a_register() {
    let mut current = sample(1);
    let saved = current;
    let mut n = 0;
    // SAFETY: the local test frame has no other users.
    let result = unsafe {
        answer(&raw mut current, true, |_| {
            n += 1;
            None
        })
    };
    assert_eq!(result, LocalReturn::Declined);
    assert_eq!(n, 1);
    assert_eq!(bytes(&current), bytes(&saved));
    current.code32 = 1;
    let saved = current;
    // SAFETY: as above. Compatibility mode cannot run this callback.
    let result = unsafe { answer(&raw mut current, false, |_| panic!()) };
    assert_eq!(result, LocalReturn::Unavailable);
    assert_eq!(bytes(&current), bytes(&saved));
}

#[test]
fn all_928_bytes_match_the_sanitized_copied_reply_with_or_without_ymm() {
    for avx in [false, true] {
        for value in [0, 123, u64::MAX] {
            let mut frame = sample(value);
            let mut expected = frame;
            expected.clear_unsaved_bytes(avx);
            expected.rax = value;
            expected.rflags = (expected.rflags & 0xcd5) | 0x202;
            let mx = u32::from_le_bytes(expected.fpu[24..28].try_into().unwrap()) & 0xffbf;
            expected.fpu[24..28].copy_from_slice(&mx.to_le_bytes());
            // SAFETY: a single private host test frame. No active trampoline.
            let result = unsafe {
                answer(&raw mut frame, avx, |call| {
                    assert_eq!(
                        (call.rax, call.cr3, call.rip, call.rsp),
                        (228, 0x23000, 0x4000, 0x8000)
                    );
                    assert_eq!(call.args, [1, 0x7000, 50]);
                    Some(value)
                })
            };
            assert_eq!(result, LocalReturn::Published);
            assert_eq!(bytes(&frame), bytes(&expected));
        }
    }
}

// The BSP storage is shared with the scheduler's existing host test.
// Call only from that same test, never from an independent test thread.
pub(in crate::syscall) fn exercise_token() {
    let base = ptr::addr_of_mut!(orbita_ring3_context_slots) as usize;
    let parent = capture(0);
    let child = capture(1);
    let selected = gate(base, 2);
    // SAFETY: the host test never enters ring 3. It is the sole test
    // allowed to use this gate's static slots or pending word.
    unsafe {
        let old = (*parent, *child, orbita_last_frame, orbita_ring3_context);
        let original = sample(100);
        *parent = original;
        *child = sample(200);
        orbita_last_frame = child;
        orbita_ring3_context = selected.next as *mut Ring3Context;
        let stale = Gate {
            last: parent as usize,
            ..selected
        };
        assert_eq!(publish(stale, |_| panic!()), LocalReturn::Unavailable);
        assert_eq!(publish(selected, |_| None), LocalReturn::Declined);
        assert_eq!({ orbita_switch_target }, 0);
        assert_eq!(publish(selected, |_| Some(44)), LocalReturn::Published);
        let tagged = child as u64 | SAME;
        assert_eq!({ orbita_switch_target }, tagged);
        assert_eq!((*child).rax, 44);
        assert_eq!(bytes(&*parent), bytes(&original));
        assert!(take_unwound(tagged).is_none());
        // Model the trampoline decrement before the scheduler takes a
        // pending result. An old level or untagged pointer cannot donate.
        orbita_ring3_context = (selected.next - STRIDE) as *mut Ring3Context;
        assert!(take_unwound(tagged & !SAME).is_none());
        assert!(take_unwound(parent as u64 | SAME).is_none());
        let taken = super::super::take_pending_switch().unwrap();
        assert_eq!(bytes(&taken), bytes(&*child));
        assert!(super::super::take_pending_switch().is_none());
        (*parent, *child, orbita_last_frame, orbita_ring3_context) = old;
    }
}
