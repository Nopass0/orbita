//! Run only constant test vectors, never package bytes, in a separate
//! executable. Replace each recorded two-byte service site with RET / INT3
//! so the host can read registers without executing an Orbita syscall.
extern crate std;
use super::*;
use alloc::{format, string::String};
use core::fmt::Write;
use std::{
    env, fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug)]
struct Case {
    ops: Vec<Op>,
    initial: [u64; 2],
    result: u64,
    request: u32,
    cost: u32,
}

fn bits(n: i32) -> u64 {
    u64::from(n as u32)
}

fn unary(op: Op, initial: i32, result: i32) -> Case {
    Case {
        ops: vec![op, Op::Return(Some(0))],
        initial: [bits(initial), 0],
        result: bits(result),
        request: 2,
        cost: 2,
    }
}

fn cpu(cases: Vec<Case>) {
    std::println!("Running {} fixed x86-64 cases", cases.len());
    let dir = env::temp_dir().join(format!(
        "orbita-activity-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    // Bound a bad back edge even when a test first fails in CI.
    let mut src =
        String::from(".text\n.globl _start\n_start:\nmov $37,%eax\nmov $4,%edi\nsyscall\n");
    for (i, c) in cases.iter().enumerate() {
        let mut image = Image::compile(&[body(c.ops.clone())]).unwrap();
        let entry = image.methods[0][0].start;
        for resume in image.methods[0]
            .iter()
            .map(|s| s.resume)
            .chain([TRAP_END, EXHAUSTED + TRAP_END])
            .filter(|&v| v != 0)
        {
            let raw = &mut image.code[(resume - 2) as usize..resume as usize];
            assert_eq!(raw, &[0x0f, 0x05]);
            raw.copy_from_slice(&[0xc3, 0xcc]);
        }
        writeln!(src, ".pushsection .text.test,\"ax\"\nimage{i}:").unwrap();
        for byte in image.code {
            writeln!(src, ".byte {byte}").unwrap();
        }
        writeln!(src,".popsection\n.pushsection .data\nresult{i}: .quad 0,0\nslots{i}: .quad {},{}\n.zero {}\n.popsection", c.initial[0], c.initial[1], 8*(MAX_REGISTERS-2)).unwrap();
        writeln!(
            src,
            "lea slots{i}(%rip),%rdi
mov $128,%r8d
mov $-1,%r9d
call image{i}+{entry}
mov %rax,result{i}(%rip)
mov %r8,result{i}+8(%rip)
mov $1,%eax
mov $1,%edi
lea result{i}(%rip),%rsi
mov $24,%edx
syscall"
        )
        .unwrap();
    }
    src.push_str("mov $60,%eax\nxor %edi,%edi\nsyscall\n.section .note.GNU-stack,\"\",@progbits\n");
    fs::write(dir.join("cases.s"), src).unwrap();
    let cc = Command::new("cc")
        .current_dir(&dir)
        .args(["-static", "-nostdlib", "cases.s", "-o", "check"])
        .status()
        .unwrap();
    assert!(cc.success());
    let run = Command::new(dir.join("check")).output().unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert!(
        run.status.success(),
        "stopped after {} cases: {:?}",
        run.stdout.len() / 24,
        run.status
    );
    check_results(&cases, &run.stdout);
}

#[path = "aarch64_cpu.rs"]
mod aarch64_cpu;

fn check_results(cases: &[Case], output: &[u8]) {
    assert_eq!(output.len(), 24 * cases.len());
    for (c, data) in cases.iter().zip(output.as_chunks::<24>().0) {
        let word = |n: usize| u64::from_le_bytes(data[n * 8..][..8].try_into().unwrap());
        assert_eq!(word(0), c.request.into(), "{c:?}");
        assert_eq!(word(1), u64::from(128u32.wrapping_sub(c.cost)), "{c:?}");
        if c.request != 0 && c.request != u32::MAX {
            assert_eq!(word(2), c.result, "{c:?}");
        } else if c.request == 0 && c.cost == 1 {
            // An invalid first operand must trap before the destination is written.
            assert_eq!(word(2), c.initial[0], "{c:?}");
        }
    }
}

#[test]
fn arithmetic_and_float_conversions_on_x86() {
    cpu(arithmetic_cases());
}

fn arithmetic_cases() -> Vec<Case> {
    let mut tests = Vec::new();
    for x in [i32::MIN, -257, -1, 0, 1, 129, i32::MAX] {
        tests.push(unary(Op::Unary(Unary::NegInt, 0, 0), x, x.wrapping_neg()));
        tests.push(unary(
            Op::Unary(Unary::IntToByte, 0, 0),
            x,
            i32::from(x as i8),
        ));
        tests.push(unary(
            Op::Unary(Unary::IntToFloat, 0, 0),
            x,
            (x as f32).to_bits() as i32,
        ));
        for y in [-33i32, -1, 0, 1, 7, 32] {
            for op in 0..=10 {
                for literal in [false, true] {
                    let valid = y != 0 || !matches!(op, 3 | 4);
                    let result = if op == 1 && literal {
                        y.wrapping_sub(x)
                    } else {
                        crate::activity::arithmetic(op, x, y).unwrap_or_default()
                    };
                    let insn = if literal {
                        Op::Literal {
                            operation: op,
                            dst: 0,
                            left: 0,
                            right: y,
                        }
                    } else {
                        Op::Math {
                            operation: op,
                            dst: 0,
                            left: 0,
                            right: 1,
                        }
                    };
                    tests.push(Case {
                        ops: vec![insn, Op::Return(Some(0))],
                        initial: [bits(x), bits(y)],
                        result: bits(result),
                        request: if valid { 2 } else { 0 },
                        cost: if valid { 2 } else { 1 },
                    });
                }
            }
        }
    }
    for f in [
        f32::NEG_INFINITY,
        -2147483648.,
        -6.75,
        0.,
        1.9,
        2147483520.,
        2147483648.,
        f32::INFINITY,
        f32::NAN,
    ] {
        tests.push(unary(
            Op::Unary(Unary::FloatToInt, 0, 0),
            f.to_bits() as i32,
            f as i32,
        ));
    }
    for op in 22..=25 {
        let (x, y) = (37.5f32.to_bits() as i32, (-2f32).to_bits() as i32);
        let mut c = unary(
            Op::Math {
                operation: op,
                dst: 0,
                left: 0,
                right: 1,
            },
            x,
            crate::activity::arithmetic(op, x, y).unwrap(),
        );
        c.initial[1] = bits(y);
        tests.push(c);
    }
    tests
}

#[test]
fn bitwise_negation_and_narrowing_on_x86() {
    cpu(unary_cases());
}

fn unary_cases() -> Vec<Case> {
    let mut cases = Vec::new();
    let mut add = |operation, x: i32, expected| {
        assert_eq!(
            crate::activity::unary(operation, x),
            expected,
            "{operation:?} {x:x}"
        );
        for src in [0, 1] {
            let mut initial = [u64::MAX; 2];
            initial[usize::from(src)] = bits(x);
            cases.push(Case {
                ops: vec![Op::Unary(operation, 0, src), Op::Return(Some(0))],
                initial,
                result: bits(expected),
                request: 2,
                cost: 2,
            });
        }
    };
    for x in [
        i32::MIN,
        -32769,
        -32768,
        -1,
        0,
        1,
        32767,
        32768,
        65535,
        65536,
        0x1234_d800,
        0x1234_5678,
        i32::MAX,
    ] {
        add(Unary::NotInt, x, !x);
        add(Unary::IntToChar, x, x & 0xffff);
        add(Unary::IntToShort, x, (x << 16) >> 16);
    }
    // Both signs of zero, the smallest subnormal, 1.5, infinity, and
    // signalling and quiet NaNs. Never pass the payload through the FPU.
    for (positive, negative) in [
        (0, 0x8000_0000u32),
        (1, 0x8000_0001),
        (0x3fc0_0000, 0xbfc0_0000),
        (0x7f80_0000, 0xff80_0000),
        (0x7f81_2345, 0xff81_2345),
        (0x7fc5_4321, 0xffc5_4321),
    ] {
        add(Unary::NegFloat, positive, negative as i32);
        add(Unary::NegFloat, negative as i32, positive);
    }
    for operation in [
        Unary::NotInt,
        Unary::NegFloat,
        Unary::IntToChar,
        Unary::IntToShort,
    ] {
        // Read back both the result in v15 and the original source in v0.
        let x = 0x1234_cdef;
        cases.push(Case {
            ops: vec![
                Op::Unary(operation, 15, 0),
                Op::Math {
                    operation: 7, // xor-int
                    dst: 0,
                    left: 15,
                    right: 0,
                },
                Op::Return(Some(0)),
            ],
            initial: [bits(x), 0],
            result: bits(crate::activity::unary(operation, x) ^ x),
            request: 3,
            cost: 3,
        });
        for bad in [1u64 << 32, u64::MAX] {
            cases.push(Case {
                ops: vec![Op::Unary(operation, 0, 1), Op::Return(Some(0))],
                initial: [42, bad],
                result: 0,
                request: 0,
                cost: 1,
            });
        }
    }
    cases
}

#[test]
fn loops_aliases_signed_and_reference_comparisons_on_x86() {
    cpu(comparison_cases());
}

#[test]
fn provider_initialization_native_thread_reference_comparison_on_x86() {
    // The frame aliases equal object slots. A different thread receives
    // a distinct opaque slot even though both words are reference tags.
    let owner = 1u64 << 32;
    let mut cases = Vec::new();
    for (current, result, cost) in [(owner, 1, 4), (owner + 1, 0, 3)] {
        cases.push(Case {
            ops: vec![
                Op::If {
                    condition: 1,
                    left: 0,
                    right: Some(1),
                    target: 3,
                },
                Op::Const(0, 1),
                Op::Goto(4),
                Op::Const(0, 0),
                Op::Return(Some(0)),
            ],
            initial: [owner, current],
            result,
            request: 5,
            cost,
        });
    }
    cpu(cases);
}

#[test]
fn float_comparisons_on_x86() {
    cpu(float_comparison_cases());
}

fn float_comparison_cases() -> Vec<Case> {
    // Keep signalling NaNs as raw words all the way to the emitted code.
    // Rust's partial order is an independent oracle for both integer paths.
    let words: [u32; 14] = [
        0xffc0_0001,
        0xff80_0001,
        0xff80_0000,
        0xff7f_ffff,
        0xbf80_0000,
        0x8000_0001,
        0x8000_0000,
        0,
        1,
        0x3f80_0000,
        0x7f7f_ffff,
        0x7f80_0000,
        0x7f80_0001,
        0x7fc0_0001,
    ];
    let mut cases = Vec::new();
    for nan_greater in [false, true] {
        // Alias the destination to each input in turn.
        let op = Op::CompareFloat {
            dst: 0,
            left: u8::from(nan_greater),
            right: u8::from(!nan_greater),
            nan_greater,
        };
        for x in words {
            for y in words {
                let expected = f32::from_bits(x)
                    .partial_cmp(&f32::from_bits(y))
                    .map_or(if nan_greater { 1 } else { -1 }, |cmp| cmp as i32);
                assert_eq!(
                    crate::activity::compare_float(x as i32, y as i32, nan_greater),
                    expected,
                    "{x:x} {y:x} {nan_greater}"
                );
                let pair = if nan_greater { [y, x] } else { [x, y] };
                cases.push(Case {
                    ops: vec![op, Op::Return(Some(0))],
                    initial: pair.map(u64::from),
                    result: bits(expected),
                    request: 2,
                    cost: 2,
                });
            }
        }
        for bad in [1u64 << 32, u64::MAX] {
            for initial in [[bad, 0], [0, bad]] {
                cases.push(Case {
                    ops: vec![op, Op::Return(Some(0))],
                    initial,
                    result: 0,
                    request: 0,
                    cost: 1,
                });
            }
        }
        // Typical D8 branch on the sign of the comparison result. NaN
        // takes the less-than branch only in the cmpl-float form.
        cases.push(Case {
            ops: vec![
                op,
                Op::If {
                    condition: 2,
                    left: 0,
                    right: None,
                    target: 3,
                },
                Op::Const(0, 42),
                Op::Return(Some(0)),
            ],
            initial: [0xff80_0001, 0],
            result: if nan_greater { 42 } else { bits(-1) },
            request: 4,
            cost: if nan_greater { 4 } else { 3 },
        });
    }
    cases
}

fn comparison_cases() -> Vec<Case> {
    let mut tests = vec![
        Case {
            ops: vec![
                Op::Const(47, 3),
                Op::Move(0, 47),
                Op::Literal {
                    operation: 0,
                    dst: 0,
                    left: 0,
                    right: -1,
                },
                Op::If {
                    condition: 4,
                    left: 0,
                    right: None,
                    target: 2,
                },
                Op::Goto(6),
                Op::Const(0, 8),
                Op::Return(Some(0)),
            ],
            initial: [9, 9],
            result: 0,
            request: 7,
            cost: 10,
        },
        Case {
            ops: vec![Op::Goto(0)],
            initial: [0, 0],
            result: 0,
            request: u32::MAX,
            cost: 129,
        },
        Case {
            ops: vec![Op::Nop],
            initial: [0, 0],
            result: 0,
            request: 0,
            cost: 1,
        },
        Case {
            ops: vec![Op::Move(0, 1)],
            initial: [0, u64::MAX],
            result: 0,
            request: 0,
            cost: 1,
        },
        Case {
            ops: vec![Op::Unary(Unary::NegInt, 0, 1)],
            initial: [0, 1 << 32],
            result: 0,
            request: 0,
            cost: 1,
        },
        Case {
            ops: vec![Op::Move(0, 1), Op::Return(Some(0))],
            initial: [0, 1 << 32],
            result: 1 << 32,
            request: 2,
            cost: 2,
        },
    ];
    for (x, y) in [
        (0, 0),
        (bits(-2), bits(1)),
        (2, 1),
        (1 << 32, 0),
        (1 << 32, 1 << 32),
        (0, u64::MAX),
    ] {
        for condition in 0..=5 {
            let (a, b) = (x as i32, y as i32);
            let take = [x == y, x != y, a < b, a >= b, a > b, a <= b][condition as usize];
            let fault = y == u64::MAX || (condition >= 2 && x.max(y) > u32::MAX.into());
            tests.push(Case {
                ops: vec![
                    Op::If {
                        condition,
                        left: 0,
                        right: Some(1),
                        target: 2,
                    },
                    Op::Const(0, 77),
                    Op::Return(Some(0)),
                ],
                initial: [x, y],
                result: if take { x } else { 77 },
                request: if fault { 0 } else { 3 },
                cost: if fault {
                    1
                } else if take {
                    2
                } else {
                    3
                },
            });
        }
    }
    // Resume after the static Context read, with either null or an
    // opaque identity whose LOW 32 bits are zero. Only an empty slot
    // and a non-null argument may reach the write service.
    let application = 1u64 << 32;
    for (owner, input, request, cost) in [
        (application, application, 4, 2),
        (application, 0, 4, 2),
        (0, 0, 4, 3),
        (0, application, 3, 3),
    ] {
        tests.push(Case {
            ops: vec![
                Op::If {
                    condition: 1,
                    left: 0,
                    right: None,
                    target: 3,
                },
                Op::If {
                    condition: 0,
                    left: 1,
                    right: None,
                    target: 3,
                },
                Op::StaticContext {
                    store: true,
                    register: 1,
                    field: 0,
                },
                Op::Return(None),
            ],
            initial: [owner, input],
            result: owner,
            request,
            cost,
        });
    }
    // Both switch encodings lower to this same sequence. Count each
    // comparison, reject tagged references even for a matching low word.
    for (value, result, request, cost) in [
        (bits(i32::MIN), 11, 5, 3),
        (bits(i32::MAX), 22, 7, 4),
        (bits(-1), 33, 9, 5),
        (bits(0), 33, 9, 5),
        (0x1_8000_0000, 0, 0, 1),
        (u64::MAX, 0, 0, 1),
    ] {
        tests.push(Case {
            ops: vec![
                Op::Case {
                    register: 1,
                    key: i32::MIN,
                    target: 3,
                },
                Op::Case {
                    register: 1,
                    key: i32::MAX,
                    target: 5,
                },
                Op::Goto(7),
                Op::Const(0, 11),
                Op::Return(Some(0)),
                Op::Const(0, 22),
                Op::Return(Some(0)),
                Op::Const(0, 33),
                Op::Return(Some(0)),
            ],
            initial: [0, value],
            result,
            request,
            cost,
        });
    }
    tests.push(Case {
        ops: vec![Op::Case {
            register: 0,
            key: -7,
            target: 0,
        }],
        initial: [bits(-7), 0],
        result: 0,
        request: u32::MAX,
        cost: 129,
    });
    tests
}

#[test]
fn java_longs_on_x86() {
    cpu(long_cases());
}

fn long_cases() -> Vec<Case> {
    use crate::dex::Long;
    let mut cases = Vec::new();
    let mut add = |mut ops: Vec<Op>, expected: Option<i32>| {
        ops.push(Op::Return(Some(0)));
        let cost = ops.len() as u32;
        cases.push(Case {
            ops,
            initial: [u64::MAX; 2],
            result: bits(expected.unwrap_or_default()),
            request: if expected.is_some() { cost } else { 0 },
            cost: if expected.is_some() { cost } else { cost - 1 },
        });
    };
    for (x, y) in [
        (i64::MIN, -1i64),
        (i64::MAX, 0),
        (1, i64::MIN),
        (-0x1234_5678_89ab_cdef, 65),
        (0x1234_5678_89ab_cdef, -63),
        (-553, 1i64 << 32),
        (1, 1),
    ] {
        let mut check = |mut ops: Vec<Op>, wanted: i64| {
            // Compare against a separately encoded constant before narrowing.
            ops.push(Op::Long(Long::Const(4, wanted)));
            ops.push(Op::Long(Long::Compare(0, 0, 4)));
            add(ops, Some(0));
        };
        for (op, expected) in [
            (Long::Move(0, 1), x),
            (Long::Neg(0, 1), x.wrapping_neg()),
            (Long::Not(0, 1), !x),
        ] {
            check(vec![Op::Long(Long::Const(1, x)), Op::Long(op)], expected);
        }
        check(
            vec![Op::Const(0, x as i32), Op::Long(Long::FromInt(0, 0))],
            i64::from(x as i32),
        );
        for (op, expected) in [
            (0, x.wrapping_add(y)),
            (1, x.wrapping_sub(y)),
            (2, x.wrapping_mul(y)),
            (3, x.wrapping_div(if y == 0 { 1 } else { y })),
            (4, x.wrapping_rem(if y == 0 { 1 } else { y })),
            (5, x & y),
            (6, x | y),
            (7, x ^ y),
            (8, x.wrapping_shl(y as u32)),
            (9, x.wrapping_shr(y as u32)),
            (10, (x as u64).wrapping_shr(y as u32) as i64),
        ] {
            if matches!(op, 3 | 4) && y == 0 {
                continue;
            }
            let rhs = if op < 8 {
                Op::Long(Long::Const(2, y))
            } else {
                Op::Const(2, y as i32)
            };
            check(
                vec![
                    Op::Long(Long::Const(0, x)),
                    rhs,
                    Op::Long(Long::Math(op, 0, 0, 2)),
                ],
                expected,
            );
        }
        add(
            vec![Op::Long(Long::Const(0, x)), Op::Long(Long::ToInt(0, 0))],
            Some(x as i32),
        );
        add(
            vec![
                Op::Long(Long::Const(0, x)),
                Op::Long(Long::Const(2, y)),
                Op::Long(Long::Compare(0, 0, 2)),
            ],
            Some(x.cmp(&y) as i32),
        );
    }
    for op in [3, 4] {
        add(
            vec![
                Op::Long(Long::Const(0, -17)),
                Op::Long(Long::Const(2, 0)),
                Op::Long(Long::Math(op, 0, 0, 2)),
            ],
            None,
        );
    }
    for reg in [0, 1] {
        add(vec![Op::Long(Long::Const(0, 8)), Op::Move(0, reg)], None);
        add(
            vec![
                Op::Long(Long::Const(0, 8)),
                Op::Const(reg, 1),
                Op::Long(Long::ToInt(0, 0)),
            ],
            None,
        );
    }
    for initial in [
        [0, 1],
        [1 << 32, u64::MAX],
        [u64::MAX, 0],
        [0xffff_fffd_0000_0042, 0xffff_fffe_0000_1111],
        [0xffff_fffe_0000_0055, 1 << 32],
        [0xffff_fffe_0000_0055, u64::MAX],
    ] {
        cases.push(Case {
            ops: vec![Op::Long(Long::ToInt(0, 0)), Op::Return(Some(0))],
            initial,
            result: 0,
            request: 0,
            cost: 1,
        });
    }
    cases
}
