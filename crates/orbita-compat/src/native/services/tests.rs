use super::*;
use crate::native::{LOW, PAGE};
use alloc::vec;

// Four private low pages, the last followed by a guard. Count allocations
// to detect reinitialization of the C runtime between calls.
struct User {
    data: Vec<u8>,
    allocations: usize,
}

impl User {
    fn new() -> Self {
        Self {
            data: vec![0; 4 * PAGE as usize],
            allocations: 0,
        }
    }
}

impl Host for User {
    fn allocate(&mut self, length: u64) -> Option<u64> {
        if self.allocations != 0 || length > PAGE {
            return None;
        }
        self.allocations += 1;
        Some(LOW)
    }
    fn read(&self, address: u64, length: usize) -> Option<&[u8]> {
        self.data
            .get(address.checked_sub(LOW)? as usize..)?
            .get(..length)
    }
    fn write(&mut self, address: u64, bytes: &[u8]) -> bool {
        let Some(slice) = address
            .checked_sub(LOW)
            .and_then(|offset| self.data.get_mut(offset as usize..))
            .and_then(|s| s.get_mut(..bytes.len()))
        else {
            return false;
        };
        slice.copy_from_slice(bytes);
        true
    }
    fn nanos(&self) -> u64 {
        0
    }
    fn unix(&self) -> Option<u64> {
        None
    }
    fn random(&mut self, _: &mut [u8]) -> bool {
        false
    }
}

#[test]
fn native_c_strings_stop_at_a_terminator_or_a_bound_before_the_guard_page() {
    let mut host = User::new();
    let top = LOW + 4 * PAGE;
    assert!(host.write(top - 3, b"ab\0"));
    assert!(host.write(top - PAGE - 1, b"x\0"));
    let mem = Memory::stopped(&mut host);
    assert_eq!(mem.text(top - 3, 4097, false), Ok(b"ab".as_slice()));
    assert_eq!(mem.text(top - 3, 2, true), Ok(b"ab".as_slice()));
    assert_eq!(mem.text(top - 3, 2, false), Err(Error::Limit));
    assert_eq!(mem.text(top - PAGE - 1, 4097, false), Ok(b"x".as_slice()));
    assert_eq!(mem.text(top, 1, false), Err(Error::Address));
    assert_eq!(mem.text(u64::MAX, 1, false), Err(Error::Address));
    assert!(host.write(top - 1, b"c"));
    assert_eq!(
        Memory::stopped(&mut host).text(top - 3, 4, false),
        Err(Error::Address)
    );
}

#[test]
fn msvcrt_streams_and_argument_vectors_use_the_callers_word_size() {
    for word in [4usize, 8] {
        let mut host = User::new();
        let imports = [
            WinCall::CrtArguments,
            WinCall::CrtStreams,
            WinCall::CrtPutsTo,
            WinCall::CrtExit,
        ];
        let stack = Stack::windows("echo.exe\0Привет\0".as_bytes(), &imports).unwrap();
        let mut engine = Services::windows(&stack, None, &imports, None).unwrap();
        let sp = LOW + 2 * PAGE;
        let output = LOW + PAGE;
        let mut invoke = |host: &mut User, api: WinCall, args: [u64; 4]| {
            if word == 4 {
                for (i, arg) in args.into_iter().enumerate() {
                    assert!(host.write(sp + 4 * (i as u64 + 1), &(arg as u32).to_le_bytes()));
                }
                engine.call32(host, api, sp)
            } else {
                engine.call(host, api, args, sp)
            }
        };
        assert_eq!(
            invoke(&mut host, imports[0], [output, output + 8, output + 16, 0]),
            Action::Resume(0)
        );
        let mem = Memory::stopped(&mut host);
        assert_eq!(mem.number(output, 4), Ok(2));
        let argv = mem.number(output + 8, word).unwrap();
        let env = mem.number(output + 16, word).unwrap();
        assert_eq!(mem.number(env, word), Ok(0));
        assert_eq!(mem.number(argv + 2 * word as u64, word), Ok(0));
        let text = mem.number(argv + word as u64, word).unwrap();
        assert_eq!(mem.text(text, 64, false), Ok("Привет".as_bytes()));
        let Action::Resume(stream) = invoke(&mut host, imports[1], [0; 4]) else {
            panic!()
        };
        let stdout = stream + if word == 4 { 32 } else { 48 };
        assert_eq!(
            invoke(&mut host, imports[2], [text, stdout, 0, 0]),
            Action::Resume(0)
        );
        assert_eq!(invoke(&mut host, imports[3], [0; 4]), Action::Exit(0));
        assert_eq!(host.allocations, 1);
        assert_eq!(engine.finish(0).unwrap().stdout, "Привет");
    }
}
