use super::*;
use crate::{
    runtime::{Machine, Registers},
    store::Store,
};

fn control(m: &mut Machine<'_>, args: [u64; 5]) -> Result<u64> {
    let [a, b, c, d, e] = args;
    m.syscall(
        &mut Registers {
            rax: 157,
            ..Default::default()
        },
        [a, b, c, d, e, u64::MAX],
    )
}

#[test]
fn the_abi_interleaves_low_and_high_words_in_capget_order() {
    let s = Sets {
        effective: 1 | (4 << 32),
        permitted: 2 | (5 << 32),
        inheritable: 3 | (6 << 32),
        bounding: u64::MAX,
        ambient: u64::MAX,
    };
    let output = s.record();
    for n in 0..6 {
        assert_eq!(output[n * 4..n * 4 + 4], ((n + 1) as u32).to_le_bytes());
    }
    assert_eq!(EMPTY.record(), [0; 24]);
}

#[test]
fn all_supported_bits_are_absent_and_no_raise_or_bounding_change_is_allowed() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    for bit in 0..=LAST_CAP {
        assert_eq!(control(&mut m, [23, bit, 0, 0, 0]), Ok(0));
        assert_eq!(control(&mut m, [24, bit, 0, 0, 0]), Err(1));
        assert_eq!(control(&mut m, [47, IS_SET, bit, 0, 0]), Ok(0));
        assert_eq!(control(&mut m, [47, RAISE, bit, 0, 0]), Err(1));
        assert_eq!(control(&mut m, [47, LOWER, bit, 0, 0]), Ok(0));
        assert_eq!(control(&mut m, [47, IS_SET, bit, 0, 0]), Ok(0));
    }
    assert_eq!(control(&mut m, [47, CLEAR_ALL, 0, 0, 0]), Ok(0));
    assert_eq!(control(&mut m, [39, 0, 0, 0, 0]), Ok(0));
    assert_eq!(control(&mut m, [38, 1, 0, 0, 0]), Ok(0));
    assert_eq!(control(&mut m, [47, CLEAR_ALL, 0, 0, 0]), Ok(0));
    assert_eq!(control(&mut m, [39, 0, 0, 0, 0]), Ok(1));
}

#[test]
fn invalid_bit_numbers_and_ambient_arguments_do_not_alias_valid_values() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    for bit in [41, 63, 64, 1 << 32, u64::MAX] {
        assert_eq!(control(&mut m, [23, bit, 0, 0, 0]), Err(22));
        assert_eq!(control(&mut m, [24, bit, 0, 0, 0]), Err(1));
        for op in [IS_SET, LOWER, RAISE, CLEAR_ALL] {
            assert_eq!(control(&mut m, [47, op, bit, 0, 0]), Err(22));
        }
    }
    for op in [IS_SET, LOWER, RAISE, CLEAR_ALL] {
        assert_eq!(control(&mut m, [47, op, 0, 1, 0]), Err(22));
        assert_eq!(control(&mut m, [47, op, 0, 0, 1 << 32]), Err(22));
    }
    assert_eq!(control(&mut m, [47, CLEAR_ALL, 1, 0, 0]), Err(22));
    for op in [0, 5, 1 << 32, u64::MAX] {
        assert_eq!(control(&mut m, [47, op, 0, 0, 0]), Err(22));
    }
}
