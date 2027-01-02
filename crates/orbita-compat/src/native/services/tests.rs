mod clock;
mod parameters;
mod system;
mod exports;

use super::*;
use crate::native::{LOW, PAGE};
use alloc::vec;

// Four private low pages, the last followed by a guard. Count allocations
// to detect reinitialization of the C runtime between calls.
struct User {
    fixed: Option<crate::native::AddressSpace>,
    windows: crate::native::WinHeap,
    installed: Vec<(u64, u64)>,
    data: Vec<u8>,
    allocations: usize,
    release_attempts: usize,
    can_release: bool,
    now: u64,
    utc: Option<u64>,
    processors: Option<(u32, u32)>,
    entropy: Option<u8>,
    fills: usize,
    read_only: bool,
}

impl User {
    fn new() -> Self {
        Self {
            data: vec![0; 4 * PAGE as usize],
            allocations: 0,
            fixed: None,
            windows: crate::native::WinHeap::default(),
            installed: Vec::new(),
            release_attempts: 0,
            can_release: false,
            now: 0,
            utc: None,
            processors: None,
            entropy: None,
            fills: 0,
            read_only: false,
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
    fn query_windows(&self, address: u64) -> Result<crate::native::WinRegion> {
        self.windows
            .query(self.fixed.as_ref().ok_or(Error::Service)?, address)
    }
    fn reserve_windows(&mut self, length: u64) -> Option<u64> {
        self.windows.reserve(length)
    }
    fn commit_windows(&mut self, address: u64, length: u64) -> Result<u64> {
        self.windows.commit(address, length, |p, n| {
            self.installed.push((p, n));
            true
        })
    }
    fn release(&mut self, base: u64) -> bool {
        self.release_attempts += 1;
        if base != LOW {
            return self.windows.release(base, |_, _| true);
        }
        if !self.can_release || self.allocations != 1 {
            return false;
        }
        self.allocations = 0;
        self.data[..PAGE as usize].fill(0);
        true
    }
    fn read(&self, address: u64, length: usize) -> Option<&[u8]> {
        self.data
            .get(address.checked_sub(LOW)? as usize..)?
            .get(..length)
    }
    fn write(&mut self, address: u64, bytes: &[u8]) -> bool {
        if self.read_only {
            return false;
        }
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
    fn processors(&self) -> Option<(u32, u32)> {
        self.processors
    }
    fn nanos(&self) -> u64 {
        self.now
    }
    fn unix_nanos(&self) -> Option<u64> {
        self.utc
    }
    fn unix(&self) -> Option<u64> {
        None
    }
    fn random(&mut self, bytes: &mut [u8]) -> bool {
        self.fills += 1;
        bytes.fill(self.entropy.unwrap_or(0xcc));
        self.entropy.is_some()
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
fn both_windows_abis_decode_a_symbol_ending_at_the_last_mapped_byte() {
    for word in [4, 8] {
        let mut host = User::new();
        let imports = [WinCall::Undecorate];
        let stack = Stack::windows(b"symbols.exe\0", &imports).unwrap();
        let mut engine = Services::windows(&stack, None, &imports, None).unwrap();
        let symbol = b"?answer@api@@YAHXZ\0";
        let src = LOW + 4 * PAGE - symbol.len() as u64;
        let dst = LOW + PAGE;
        let sp = LOW + 2 * PAGE;
        assert!(host.write(src, symbol));
        let args = [src, dst, 65536, 0x80];
        let action = if word == 4 {
            for (i, arg) in args.into_iter().enumerate() {
                assert!(host.write(sp + 4 * (i as u64 + 1), &(arg as u32).to_le_bytes()));
            }
            engine.call32(&mut host, imports[0], sp)
        } else {
            engine.call(&mut host, imports[0], args, sp)
        };
        let expected = b"int __cdecl api::answer(void)\0";
        assert_eq!(action, Action::Resume(expected.len() as u64 - 1));
        assert_eq!(host.read(dst, expected.len()), Some(expected.as_slice()));
    }
}

fn invoke_abi(
    engine: &mut Services,
    host: &mut User,
    ia32: bool,
    call: WinCall,
    args: &[u64],
) -> Action {
    let sp = LOW + 2 * PAGE;
    let words32 = args.len() + usize::from(!ia32 && call == WinCall::Seek);
    assert_eq!(call.api().x86_cleanup(), 4 * words32 as u64);
    let mut regs = [0; 4];
    for (i, &arg) in args.iter().enumerate() {
        if ia32 {
            assert!(host.write(sp + 4 * (i as u64 + 1), &(arg as u32).to_le_bytes()));
        } else if i < 4 {
            regs[i] = arg;
        } else {
            assert!(host.write(sp + 8 * (i as u64 + 1), &arg.to_le_bytes()));
        }
    }
    if ia32 {
        engine.call32(host, call, sp)
    } else {
        engine.call(host, call, regs, sp)
    }
}

#[test]
fn both_abis_read_a_utf8_message_across_pages_and_stop_at_the_guard() {
    let imports = [WinCall::MessageA];
    let stack = Stack::windows(b"window.exe\0", &imports).unwrap();
    let exe = include_bytes!("../../../tests/examples/window.exe");
    let task = Task::new("window.exe", exe.to_vec(), &[]).unwrap();
    assert!(matches!(
        Services::windows(&stack, Some(&task), &imports, None),
        Err(Error::WindowRequired)
    ));
    let task = task.with_window().unwrap();
    for ia32 in [true, false] {
        let mut host = User::new();
        let mut engine = Services::windows(&stack, Some(&task), &imports, None).unwrap();
        let end = LOW + 4 * PAGE;
        let title = "Заголовок\0";
        let caption = end - title.len() as u64;
        let body = LOW + PAGE - 1;
        assert!(host.write(caption, title.as_bytes()));
        assert!(host.write(body, "Текст\r\n🙂\0".as_bytes()));
        let args = [0, body, caption, 0x41];
        assert_eq!(
            invoke_abi(&mut engine, &mut host, ia32, imports[0], &args),
            Action::Exit(126)
        );
        assert!(!engine.failed());
        let message = engine.question().unwrap();
        assert_eq!(message.title, "Заголовок");
        assert_eq!(message.text, "Текст\n🙂");
        assert_eq!(message.icon, crate::DialogIcon::Information);
        assert!(message.can_cancel && message.form.is_none());
        assert!(engine.question().is_none());
        assert!(host.write(end - 1, b"x"));
        assert_eq!(
            invoke_abi(&mut engine, &mut host, ia32, imports[0], &args),
            Action::Exit(126)
        );
        assert!(engine.failed() && engine.question().is_none());
    }
}

#[test]
fn both_windows_abis_keep_the_choice_and_icon_from_narrow_and_wide_questions() {
    for short in [true, false] {
        for call in [WinCall::MessageA, WinCall::Message] {
            for (flags, primary, cancel) in [
                (0x24, crate::DialogPrimary::Yes, false),
                (0x25, crate::DialogPrimary::Retry, true),
            ] {
                let imports = [call];
                let stack = Stack::windows(b"window.exe\0", &imports).unwrap();
                let exe = include_bytes!("../../../tests/examples/window.exe");
                let task = Task::new("window.exe", exe.to_vec(), &[])
                    .unwrap()
                    .with_window()
                    .unwrap();
                let mut engine = Services::windows(&stack, Some(&task), &imports, None).unwrap();
                let mut host = User::new();
                let body = LOW + PAGE - 1;
                let text = "Проверить?\0";
                let encoded = if call == WinCall::MessageA {
                    text.as_bytes().to_vec()
                } else {
                    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
                };
                assert!(host.write(body, &encoded));
                assert_eq!(
                    invoke_abi(&mut engine, &mut host, short, call, &[0, body, 0, flags]),
                    Action::Exit(126)
                );
                let prompt = engine.question().unwrap();
                assert!(!engine.failed());
                assert_eq!(prompt.text, "Проверить?");
                assert_eq!(prompt.icon, crate::DialogIcon::Question);
                assert_eq!(prompt.primary, Some(primary));
                assert_eq!(prompt.can_cancel, cancel);
                assert!(prompt.button(1, true).is_some());
                assert!(prompt.button(1, false).is_some());
            }
        }
    }
}

#[test]
fn both_abis_keep_narrow_and_wide_readers_independent_across_seeks_and_closes() {
    use WinCall::*;
    let imports = [
        OpenA,
        Open,
        Read,
        SetFilePointer,
        Seek,
        Close,
        LastError,
        Information,
    ];
    let task = Task::new(
        "reader.exe",
        include_bytes!("../../../tests/examples/reader.exe").to_vec(),
        &[],
    )
    .unwrap()
    .with_input("тест.txt", b"sample".to_vec())
    .unwrap();
    let stack = Stack::windows(b"reader.exe\0", &imports).unwrap();
    for ia32 in [true, false] {
        let mut engine = Services::windows(&stack, Some(&task), &imports, None).unwrap();
        let mut host = User::new();
        let (path, data, out) = (LOW, LOW + PAGE, LOW + PAGE + 128);
        let mut invoke =
            |host: &mut User, call, args: &[u64]| invoke_abi(&mut engine, host, ia32, call, args);
        let invalid = Action::Resume(u64::MAX);
        let ok = Action::Resume(1);
        assert!(host.write(path, "тест.txt\0".as_bytes()));
        let open = [path, 0x8000_0000, 1, 0, 3, 0x80, 0];
        let Action::Resume(a) = invoke(&mut host, OpenA, &open) else {
            panic!()
        };
        assert_ne!(a, u64::MAX);
        let read = |h, n| [h, data, n, out, 0];
        assert_eq!(invoke(&mut host, Read, &read(a, 2)), ok);
        assert_eq!(host.read(data, 2).unwrap(), b"sa");
        let wide: Vec<_> = "C:\\тест.txt\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(host.write(path, &wide));
        let exclusive = [path, 0x8000_0000, 6, 0, 3, 0x80, 0];
        assert_eq!(invoke(&mut host, Open, &exclusive), invalid);
        assert_eq!(invoke(&mut host, LastError, &[]), Action::Resume(32));
        let Action::Resume(w) = invoke(&mut host, Open, &open) else {
            panic!()
        };
        assert_ne!(w, u64::MAX);
        assert_ne!(w, a);
        assert_eq!(invoke(&mut host, Information, &[a, out]), ok);
        let identity = host.read(out, 52).unwrap().to_vec();
        assert_eq!(invoke(&mut host, Information, &[w, out]), ok);
        assert_eq!(host.read(out, 52).unwrap(), identity);
        assert_eq!(invoke(&mut host, Read, &read(w, 1)), ok);
        assert_eq!(host.read(data, 1).unwrap(), b"s");
        assert_eq!(
            invoke(&mut host, SetFilePointer, &[w, 3, 0, 1]),
            Action::Resume(4)
        );
        assert_eq!(invoke(&mut host, Read, &read(a, 2)), ok);
        assert_eq!(host.read(data, 2).unwrap(), b"mp");
        // SetFilePointerEx takes two words for LARGE_INTEGER on x86.
        let far = (1u64 << 32) + 9;
        let seek = if ia32 {
            vec![a, 9, 1, out, 0]
        } else {
            vec![a, far, out, 0]
        };
        assert_eq!(invoke(&mut host, Seek, &seek), ok);
        assert_eq!(host.read(out, 8).unwrap(), far.to_le_bytes());
        assert_eq!(invoke(&mut host, Close, &[a]), ok);
        assert_eq!(invoke(&mut host, Read, &read(a, 1)), Action::Resume(0));
        assert_eq!(invoke(&mut host, LastError, &[]), Action::Resume(6));
        assert_eq!(invoke(&mut host, Read, &read(w, 5)), ok);
        assert_eq!(host.read(out, 4).unwrap(), 2u32.to_le_bytes());
        assert_eq!(host.read(data, 2).unwrap(), b"le");
        assert_eq!(invoke(&mut host, Close, &[w]), ok);
        let Action::Resume(next) = invoke(&mut host, Open, &exclusive) else {
            panic!()
        };
        assert!(![a, w, u64::MAX].contains(&next));
        assert_eq!(invoke(&mut host, Open, &open), invalid);
        assert_eq!(invoke(&mut host, LastError, &[]), Action::Resume(32));
        assert_eq!(invoke(&mut host, Read, &read(next, 2)), ok);
        assert_eq!(host.read(data, 2).unwrap(), b"sa");
    }
}

#[test]
fn both_abis_query_the_same_open_snapshot_without_moving_its_cursor() {
    use WinCall::*;
    let imports = [
        OpenA,
        AttributesA,
        AttributesExA,
        Information,
        FinalPathA,
        FinalPathW,
        Read,
        Close,
        LastError,
    ];
    let task = Task::new(
        "reader.exe",
        include_bytes!("../../../tests/examples/reader.exe").to_vec(),
        &[],
    )
    .unwrap()
    .with_input("a🪐", b"sample".to_vec())
    .unwrap();
    let stack = Stack::windows(b"reader.exe\0", &imports).unwrap();
    for ia32 in [true, false] {
        let mut engine = Services::windows(&stack, Some(&task), &imports, None).unwrap();
        let mut host = User::new();
        let mut invoke =
            |host: &mut User, call, args: &[u64]| invoke_abi(&mut engine, host, ia32, call, args);
        let top = LOW + 4 * PAGE;
        let name = "C:\\a🪐\0".as_bytes();
        let path = top - name.len() as u64;
        let high = 1u64 << 32;
        let ok = Action::Resume(1);
        assert!(host.write(path, name));
        assert_eq!(invoke(&mut host, AttributesA, &[path]), ok);
        assert_eq!(invoke(&mut host, AttributesExA, &[path, high, LOW]), ok);
        assert_eq!(host.read(LOW + 32, 4).unwrap(), 6u32.to_le_bytes());
        let mut args = [path, high | 0x8000_0000, 1, 0, high | 3, 0, 1];
        assert_eq!(invoke(&mut host, OpenA, &args), Action::Resume(u64::MAX));
        assert_eq!(invoke(&mut host, LastError, &[]), Action::Resume(5));
        args[6] = 0;
        let Action::Resume(h) = invoke(&mut host, OpenA, &args) else {
            panic!()
        };
        let read = [h, LOW + 64, 1, LOW + 68, 0];
        assert_eq!(invoke(&mut host, Read, &read), ok);
        assert_eq!(host.read(LOW + 64, 1).unwrap(), b"s");
        assert_eq!(invoke(&mut host, Information, &[h, top - 52]), ok);
        let expected: Vec<u8> = [1u32, 0, 0, 0, 0, 0, 0, 1, 0, 6, 1, 0, 1]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        assert_eq!(host.read(top - 52, 52).unwrap(), expected);
        for (flags, text) in [(0, "\\\\?\\C:\\a🪐\0"), (4, "\\a🪐\0")] {
            for (api, width) in [(FinalPathA, 1), (FinalPathW, 2)] {
                let bytes = if width == 1 {
                    text.as_bytes().to_vec()
                } else {
                    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
                };
                let required = (bytes.len() / width) as u64;
                let dst = top - bytes.len() as u64;
                let size = Action::Resume(required);
                assert_eq!(invoke(&mut host, api, &[h, 0, 0, flags]), size);
                assert_eq!(invoke(&mut host, api, &[h, top, required - 1, flags]), size);
                assert_eq!(
                    invoke(&mut host, api, &[h, dst, high | required, high | flags | 8]),
                    Action::Resume(required - 1)
                );
                assert_eq!(host.read(dst, bytes.len()).unwrap(), bytes);
            }
        }
        assert_eq!(invoke(&mut host, Read, &read), ok);
        assert_eq!(host.read(LOW + 64, 1).unwrap(), b"a");
        assert_eq!(invoke(&mut host, Close, &[h]), ok);
        for invalid in [h, 0, 1, 2, 0x100, 0x3_0000] {
            assert_eq!(
                invoke(&mut host, Information, &[invalid, top]),
                Action::Resume(0)
            );
            assert_eq!(invoke(&mut host, LastError, &[]), Action::Resume(6));
            assert_eq!(
                invoke(&mut host, FinalPathA, &[invalid, top, 100, 0]),
                Action::Resume(0)
            );
            assert_eq!(invoke(&mut host, LastError, &[]), Action::Resume(6));
        }
        assert!(engine.finish(0).is_ok());
    }
}

#[test]
fn file_discovery_uses_both_abis_and_checks_all_six_search_arguments() {
    let imports = [
        WinCall::FindFirstEx,
        WinCall::FindNext,
        WinCall::FindClose,
        WinCall::Attributes,
        WinCall::AttributesEx,
        WinCall::LastError,
    ];
    let task = Task::new(
        "reader.exe",
        include_bytes!("../../../tests/examples/reader.exe").to_vec(),
        &[],
    )
    .unwrap()
    .with_input("a🪐", b"sample".to_vec())
    .unwrap();
    let stack = Stack::windows(b"reader.exe\0", &imports).unwrap();
    for ia32 in [true, false] {
        let mut engine = Services::windows(&stack, Some(&task), &imports, None).unwrap();
        let mut host = User::new();
        let path = LOW;
        let result = LOW + 4 * PAGE - 592;
        let named: Vec<_> = "a🪐\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(host.write(path, &named));
        let mut invoke =
            |host: &mut User, call, args: &[u64]| invoke_abi(&mut engine, host, ia32, call, args);
        let ok = Action::Resume(1);
        assert_eq!(invoke(&mut host, WinCall::Attributes, &[path]), ok);
        let out = LOW + 4 * PAGE - 36;
        assert_eq!(
            invoke(&mut host, WinCall::AttributesEx, &[path, 0, out]),
            ok
        );
        assert_eq!(host.read(out + 32, 4).unwrap(), 6u32.to_le_bytes());
        assert!(host.write(path, b"*\0.\0*\0\0\0"));
        assert!(host.write(result, &[0xcc; 592]));
        let high = 1u64 << 32;
        for (i, value) in [(1, 2), (3, 1), (4, if ia32 { 1 } else { high }), (5, 8)] {
            let mut args = [path, 0, result, 0, 0, 0];
            args[i] = value;
            assert_eq!(
                invoke(&mut host, WinCall::FindFirstEx, &args),
                Action::Resume(u64::MAX)
            );
            assert_eq!(
                invoke(&mut host, WinCall::LastError, &[]),
                Action::Resume(87)
            );
            assert_eq!(host.read(result, 592).unwrap(), &[0xcc; 592]);
        }
        let args = [path, high | 1, result, high, 0, high | 3];
        let Action::Resume(h) = invoke(&mut host, WinCall::FindFirstEx, &args) else {
            panic!()
        };
        assert_eq!(
            host.read(result + 44, named.len()).unwrap(),
            named.as_slice()
        );
        assert_eq!(host.read(result + 564, 28).unwrap(), &[0; 28]);
        assert_eq!(
            invoke(&mut host, WinCall::FindNext, &[h, result]),
            Action::Resume(0)
        );
        assert_eq!(
            invoke(&mut host, WinCall::LastError, &[]),
            Action::Resume(18)
        );
        assert_eq!(invoke(&mut host, WinCall::FindClose, &[h]), ok);
        assert_eq!(
            invoke(&mut host, WinCall::FindClose, &[h]),
            Action::Resume(0)
        );
        assert_eq!(
            invoke(&mut host, WinCall::LastError, &[]),
            Action::Resume(6)
        );
        assert!(engine.finish(0).is_ok());
    }
}

#[test]
fn both_windows_abis_reject_console_modes_without_changing_the_pipes() {
    let imports = [
        WinCall::Handle,
        WinCall::SetError,
        WinCall::LastError,
        WinCall::SetMode,
        WinCall::Mode,
        WinCall::Type,
        WinCall::Close,
    ];
    assert!(WinCall::SetMode.extended());
    assert_eq!(WinCall::SetMode.api().x86_cleanup(), 8);
    for ia32 in [true, false] {
        let stack = Stack::windows(b"mode.exe\0", &imports).unwrap();
        let mut engine = Services::windows(&stack, None, &imports, None).unwrap();
        let mut host = User::new();
        assert!(host.write(LOW, b"keep"));
        // The return address and the two stdcall words end at the guard.
        let sp = LOW + 4 * PAGE - 12;
        let mut invoke = |call, a: u64, b: u64| {
            if ia32 {
                assert!(host.write(sp + 4, &(a as u32).to_le_bytes()));
                assert!(host.write(sp + 8, &(b as u32).to_le_bytes()));
                engine.call32(&mut host, call, sp)
            } else {
                engine.call(&mut host, call, [a, b, 0, 0], sp)
            }
        };
        for selector in [-10i32, -11, -12] {
            let Action::Resume(handle) = invoke(WinCall::Handle, selector as u32 as u64, 0) else {
                panic!()
            };
            for flags in [0, 4, u32::MAX as u64] {
                assert_eq!(invoke(WinCall::SetError, 87, 0), Action::Resume(0));
                assert_eq!(invoke(WinCall::SetMode, handle, flags), Action::Resume(0));
                assert_eq!(invoke(WinCall::LastError, 0, 0), Action::Resume(6));
            }
            assert_eq!(invoke(WinCall::Type, handle, 0), Action::Resume(3));
            assert_eq!(invoke(WinCall::Mode, handle, LOW), Action::Resume(0));
            assert_eq!(invoke(WinCall::Close, handle, 0), Action::Resume(1));
            assert_eq!(invoke(WinCall::SetError, 0, 0), Action::Resume(0));
            assert_eq!(invoke(WinCall::SetMode, handle, 3), Action::Resume(0));
            assert_eq!(invoke(WinCall::LastError, 0, 0), Action::Resume(6));
        }
        assert_eq!(host.read(LOW, 4), Some(b"keep".as_slice()));
        let (stdout, stderr) = engine.streams();
        assert!(stdout.is_empty() && stderr.is_empty());
    }
}

#[test]
fn both_windows_abis_can_retry_a_declined_allocation() {
    let imports = [
        WinCall::Allocate,
        WinCall::LastError,
        WinCall::SetError,
        WinCall::CommandW,
        WinCall::Argv,
    ];
    for ia32 in [true, false] {
        let mut host = User::new();
        let stack = Stack::windows(b"alloc.exe\0", &imports)
            .unwrap()
            .at(LOW + 4 * PAGE - crate::native::STACK_SIZE);
        assert!(host.write(stack.pointer(), stack.data()));
        let mut engine = Services::windows(&stack, None, &imports, None).unwrap();
        let count = LOW + PAGE;
        assert!(host.write(count, b"keep"));
        let sp = LOW + 2 * PAGE;
        let mut invoke = |call, args: [u64; 4]| {
            if ia32 {
                for (i, arg) in args.into_iter().enumerate() {
                    assert!(host.write(sp + 4 * (i as u64 + 1), &(arg as u32).to_le_bytes()));
                }
                engine.call32(&mut host, call, sp)
            } else {
                engine.call(&mut host, call, args, sp)
            }
        };
        let null = Action::Resume(0);
        // The Win64 length would fit in the mock host if truncated to a DWORD.
        let high = 1u64 << 32;
        let size = if ia32 {
            u64::from(u32::MAX)
        } else {
            high + PAGE
        };
        assert_eq!(invoke(WinCall::Allocate, [0, 0, 0x3000, 4]), null);
        assert_eq!(invoke(WinCall::LastError, [0; 4]), Action::Resume(87));
        assert_eq!(invoke(WinCall::Allocate, [0, size, 0x3000, 4]), null);
        assert_eq!(invoke(WinCall::LastError, [0; 4]), Action::Resume(8));
        assert_eq!(
            invoke(WinCall::Allocate, [0, PAGE, high | 0x3000, high | 4]),
            Action::Resume(LOW)
        );
        let Action::Resume(line) = invoke(WinCall::CommandW, [0; 4]) else {
            panic!()
        };
        assert_eq!(invoke(WinCall::SetError, [0; 4]), null);
        assert_eq!(invoke(WinCall::Argv, [line, count, 0, 0]), null);
        assert_eq!(invoke(WinCall::LastError, [0; 4]), Action::Resume(8));
        assert_eq!(host.read(count, 4), Some(b"keep".as_slice()));
        assert_eq!(host.allocations, 1);
        assert!(engine.finish(0).is_ok());
    }
}

#[test]
fn both_abis_preserve_full_reservation_and_commit_arguments_and_last_error() {
    use WinCall::{Allocate, LastError, Release, SetError};
    let imports = [Allocate, LastError, Release, SetError];
    for ia32 in [true, false] {
        let mut host = User::new();
        if ia32 {
            let image = include_bytes!("../../../tests/examples/hello32.exe");
            let task = Task::new("hello.exe", image.to_vec(), &[]).unwrap();
            host.windows =
                crate::native::WinHeap::for_program(&task.native_ia32().unwrap().unwrap());
        }
        let stack = Stack::windows(b"split.exe\0", &imports).unwrap();
        let mut engine = Services::windows(&stack, None, &imports, None).unwrap();
        let mut invoke = |call, args: &[u64]| invoke_abi(&mut engine, &mut host, ia32, call, args);
        let high = 1u64 << 32;
        let size = if ia32 { high - 1 } else { high + 1 };
        let null = Action::Resume(0);
        for flags in [0x2000, 0x1000] {
            assert_eq!(invoke(Allocate, &[0, 0, flags, 4]), null);
            assert_eq!(invoke(LastError, &[]), Action::Resume(87));
        }
        assert_eq!(invoke(Allocate, &[0, size, 0x2000, 4]), null);
        assert_eq!(invoke(LastError, &[]), Action::Resume(8));
        assert_eq!(invoke(SetError, &[0xabcd]), null);
        let Action::Resume(a) = invoke(Allocate, &[0, 3 * PAGE, high | 0x2000, high | 4]) else {
            panic!()
        };
        assert_eq!(
            a,
            if ia32 {
                64 << 20
            } else {
                crate::native::BASE + (64 << 20)
            }
        );
        assert_eq!(invoke(LastError, &[]), Action::Resume(0xabcd));
        for (p, n) in [(a - 1, 2), (a, size), (a + 3 * PAGE - 1, 2)] {
            assert_eq!(invoke(Allocate, &[p, n, 0x1000, 4]), null);
            assert_eq!(invoke(LastError, &[]), Action::Resume(487));
        }
        if !ia32 {
            assert_eq!(invoke(Allocate, &[u64::from(a as u32), 1, 0x1000, 4]), null);
            assert_eq!(invoke(LastError, &[]), Action::Resume(487));
        }
        let unaligned = [a + 2 * PAGE - 1, 2, high | 0x1000, high | 4];
        for _ in 0..2 {
            assert_eq!(invoke(Allocate, &unaligned), Action::Resume(a + PAGE));
        }
        assert_eq!(invoke(Release, &[a + PAGE, 0, 0x8000]), null);
        assert_eq!(invoke(LastError, &[]), Action::Resume(487));
        assert_eq!(invoke(Release, &[a, 0, 0x8000]), Action::Resume(1));
        assert_eq!(invoke(Allocate, &unaligned), null);
        assert_eq!(invoke(LastError, &[]), Action::Resume(487));
        assert_eq!(host.installed, [(a + PAGE, 2 * PAGE)]);
        assert!(host.windows.blocks().next().is_none());
        assert!(!engine.failed());
    }
}

#[test]
fn allocation_failure_does_not_relax_the_output_limit() {
    let imports = [WinCall::Allocate, WinCall::Write];
    let stack = Stack::windows(b"limits.exe\0", &imports).unwrap();
    let mut engine = Services::windows(&stack, None, &imports, None).unwrap();
    let mut host = User::new();
    let sp = LOW + PAGE;
    let request = [0, PAGE + 1, 0x3000, 4];
    assert_eq!(
        engine.call(&mut host, WinCall::Allocate, request, sp),
        Action::Resume(0)
    );
    let write = [1, LOW, crate::MAX_OUTPUT as u64 + 1, 0];
    assert_eq!(
        engine.call(&mut host, WinCall::Write, write, sp),
        Action::Exit(126)
    );
    assert!(matches!(engine.finish(126), Err(Error::Limit)));
}

#[test]
fn win32_seek_consumes_five_words_and_returns_a_full_large_integer() {
    let task = Task::new(
        "reader32.exe",
        include_bytes!("../../../tests/examples/reader32.exe").to_vec(),
        &[],
    )
    .unwrap()
    .with_input("note.txt", b"sample".to_vec())
    .unwrap();
    let imports = [WinCall::Open, WinCall::Seek, WinCall::Size, WinCall::Read];
    let stack = Stack::windows(b"reader32.exe\0", &imports).unwrap();
    let mut engine = Services::windows(&stack, Some(&task), &imports, None).unwrap();
    let mut host = User::new();
    let sp = LOW + PAGE;
    let path = LOW as u32;
    let result = path + 64;
    let data = path + 128;
    assert!(host.write(LOW, b"n\0o\0t\0e\0.\0t\0x\0t\0\0\0"));
    let mut call = |host: &mut User, api: WinCall, words: &[u32]| {
        assert_eq!(api.api().x86_cleanup(), words.len() as u64 * 4);
        for (i, word) in words.iter().enumerate() {
            assert!(host.write(sp + 4 * (i as u64 + 1), &word.to_le_bytes()));
        }
        engine.call32(host, api, sp)
    };
    let open = [path, 0x8000_0000, 7, 0, 3, 0x80, 0];
    let Action::Resume(handle) = call(&mut host, WinCall::Open, &open) else {
        panic!()
    };
    let h = u32::try_from(handle).unwrap();
    let success = Action::Resume(1);
    assert_eq!(
        call(&mut host, WinCall::Seek, &[h, 2, 1, result, 0]),
        success
    );
    assert_eq!(
        host.read(result as u64, 8).unwrap(),
        0x1_0000_0002u64.to_le_bytes()
    );
    assert_eq!(call(&mut host, WinCall::Size, &[h, result]), success);
    assert_eq!(host.read(result as u64, 8).unwrap(), 6u64.to_le_bytes());
    let from_end = [h, (-2i32) as u32, u32::MAX, result, 2];
    assert_eq!(call(&mut host, WinCall::Seek, &from_end), success);
    assert_eq!(host.read(result as u64, 8).unwrap(), 4u64.to_le_bytes());
    assert_eq!(
        call(&mut host, WinCall::Read, &[h, data, 6, result, 0]),
        success
    );
    assert_eq!(host.read(result as u64, 4).unwrap(), 2u32.to_le_bytes());
    assert_eq!(host.read(data as u64, 2).unwrap(), b"le");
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

#[test]
fn utf8_input_search_writes_exactly_320_bytes_on_both_windows_abis() {
    use WinCall::{FindClose, FindFirstA, FindFirstExA, FindNextA, LastError};
    let imports = [FindFirstA, FindFirstExA, FindNextA, FindClose, LastError];
    let task = Task::new(
        "reader.exe",
        include_bytes!("../../../tests/examples/reader.exe").to_vec(),
        &[],
    )
    .unwrap()
    .with_input("тест🪐.pc", b"sample".to_vec())
    .unwrap();
    let stack = Stack::windows(b"reader.exe\0", &imports).unwrap();
    for ia32 in [true, false] {
        let mut engine = Services::windows(&stack, Some(&task), &imports, None).unwrap();
        let mut host = User::new();
        let path = LOW + PAGE - 3;
        let out = LOW + 4 * PAGE - 320;
        let mut invoke =
            |host: &mut User, call, args: &[u64]| invoke_abi(&mut engine, host, ia32, call, args);
        let invalid = Action::Resume(u64::MAX);
        assert!(host.write(out, &[0xcc; 320]));
        for (input, error) in [
            (b"*.x\0".as_slice(), 2),
            (b"\xff*\0", 1113),
            (&[b'x'; 260], 206),
        ] {
            assert!(host.write(path, input));
            assert_eq!(invoke(&mut host, FindFirstA, &[path, out]), invalid);
            assert_eq!(invoke(&mut host, LastError, &[]), Action::Resume(error));
            assert_eq!(host.read(out, 320).unwrap(), &[0xcc; 320]);
        }
        assert!(host.write(path, "C:\\тест??.pc\0".as_bytes()));
        assert_eq!(
            invoke(&mut host, FindFirstExA, &[path, 1, out, 0, 0, 8]),
            invalid
        );
        assert_eq!(invoke(&mut host, LastError, &[]), Action::Resume(87));
        let mut expected = [0u8; 320];
        expected[0] = 1;
        expected[32] = 6;
        let name = "тест🪐.pc".as_bytes();
        expected[44..44 + name.len()].copy_from_slice(name);
        for (call, args) in [
            (FindFirstA, &[path, out][..]),
            (FindFirstExA, &[path, 1, out, 0, 0, 2][..]),
        ] {
            let Action::Resume(handle) = invoke(&mut host, call, args) else {
                panic!()
            };
            assert_ne!(handle, u64::MAX);
            assert_eq!(host.read(out, 320).unwrap(), expected);
            assert_eq!(
                invoke(&mut host, FindNextA, &[handle, out]),
                Action::Resume(0)
            );
            assert_eq!(invoke(&mut host, LastError, &[]), Action::Resume(18));
            assert_eq!(invoke(&mut host, FindClose, &[handle]), Action::Resume(1));
        }
        assert_eq!(host.allocations, 0);
        assert!(engine.finish(0).is_ok());
    }
}
