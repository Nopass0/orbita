use super::*;
use crate::native::WinCall;
use alloc::vec;

fn program() -> Program<'static> {
    Program::parse(include_bytes!("../../../tests/examples/hello.elf")).unwrap()
}

#[test]
fn optional_linux_fields_never_shift_the_strings_or_the_terminal_pair() {
    let args = b"app\0\0\xff\0";
    let env = b"A=\0Z=yes\0";
    let mut p = program();
    for headers in [None, Some((0x400040, 3))] {
        p.phdr = headers;
        for random in [None, Some([0xab; 16])] {
            let s = p.stack(args, env, 41, 43, random).unwrap();
            let rng = TOP - if random.is_some() { 16 } else { 0 };
            let e = rng - env.len() as u64;
            let a = e - args.len() as u64;
            let mut words = vec![3, a, a + 4, a + 5, 0, e, e + 3, 0];
            if headers.is_some() {
                words.extend([3, 0x400040, 4, 56, 5, 3]);
            }
            words.extend([
                6,
                4096,
                9,
                p.entry(),
                11,
                41,
                12,
                41,
                13,
                43,
                14,
                43,
                23,
                0,
                31,
                a,
            ]);
            if random.is_some() {
                words.extend([25, rng]);
            }
            words.extend([0, 0]);
            let mut bytes: Vec<_> = words.into_iter().flat_map(u64::to_le_bytes).collect();
            let padding = (a - bytes.len() as u64) % 16;
            bytes.resize(bytes.len() + padding as usize, 0);
            bytes.extend(args);
            bytes.extend(env);
            if let Some(seed) = random {
                bytes.extend(seed);
            }
            assert_eq!(s.pointer(), TOP - bytes.len() as u64);
            assert_eq!(s.pointer() % 16, 0);
            assert_eq!(s.data(), bytes);
        }
    }
}

#[test]
fn maximum_empty_argument_vectors_preserve_every_offset_and_both_terminators() {
    let p = program();
    let full = vec![0; 32768];
    let stack = p.stack(&full, &full, 0, 0, None).unwrap();
    let mut words = stack
        .data()
        .chunks_exact(8)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap()));
    assert_eq!(words.next(), Some(32768));
    for base in [TOP - 65536, TOP - 32768] {
        for n in 0..32768 {
            assert_eq!(words.next(), Some(base + n));
        }
        assert_eq!(words.next(), Some(0));
    }
    for bad in [&vec![0; 32769][..], b"unterminated"] {
        assert!(matches!(
            p.stack(bad, b"", 0, 0, None),
            Err(Error::Arguments)
        ));
        assert!(matches!(
            p.stack(b"x\0", bad, 0, 0, None),
            Err(Error::Arguments)
        ));
    }
}

#[test]
fn win64_zero_padding_accounts_for_surrogate_pairs_and_final_quotes() {
    let imports = [WinCall::CommandA, WinCall::CommandW];
    let s = Stack::windows("/bin/t.exe\0\u{1f642} \\\0\0".as_bytes(), &imports).unwrap();
    let narrow = "t.exe \"\u{1f642} \\\\\" \"\"\0";
    let mut bytes = vec![0; 40];
    bytes.extend_from_slice(narrow.as_bytes());
    bytes.resize(bytes.len().next_multiple_of(2), 0);
    assert_eq!(s.1.as_ref().unwrap().wide.start, bytes.len());
    bytes.extend(narrow.encode_utf16().flat_map(u16::to_le_bytes));
    bytes.resize(40 + (bytes.len() - 40).next_multiple_of(16), 0);
    assert_eq!(s.data(), bytes);
    assert_eq!(s.pointer() % 16, 8);
    assert!(Stack::windows(b"app\0\xff\0", &imports).is_err());
    assert!(Stack::windows(&[0; 32769], &imports).is_err());
    let mut args = b"app\0".to_vec();
    args.resize(args.len() + 1024, 0);
    assert!(Stack::windows(&args, &imports).is_ok());
    args.push(0);
    assert!(Stack::windows(&args, &imports).is_err());
    let minimal = Stack::windows(&[], &[WinCall::Exit]).unwrap();
    assert_eq!(minimal.data(), &[0; 40]);
    assert!(minimal.1.is_none());
}

#[test]
fn windows_quotes_at_the_input_limit_do_not_require_a_second_encoding() {
    let mut input = b"a\0 ".to_vec();
    input.resize(32767, b'\\');
    input.push(0);
    let expected = alloc::format!("a \" {}\"\0", "\\".repeat(2 * (32767 - 3)));
    for call in [WinCall::CommandA, WinCall::CommandW] {
        let data = if call == WinCall::CommandA {
            expected.as_bytes().to_vec()
        } else {
            expected.encode_utf16().flat_map(u16::to_le_bytes).collect()
        };
        let stack = Stack::windows(&input, &[call]).unwrap();
        assert_eq!(&stack.data()[40..40 + data.len()], data);
        assert_eq!(stack.data().len(), 40 + data.len().next_multiple_of(16));
        assert!(stack.data()[40 + data.len()..].iter().all(|&b| b == 0));
    }
}
