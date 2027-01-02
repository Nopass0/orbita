use super::*;
use crate::platform::Api;
use WinCall::*;

const QUERIES: [WinCall; 2] = [SystemInfo, NativeSystemInfo];

fn service() -> Services {
    let imports = [SystemInfo, NativeSystemInfo, LastError, SetError];
    let stack = Stack::windows(b"topology.exe\0", &imports).unwrap();
    Services::windows(&stack, None, &imports, None).unwrap()
}

#[test]
fn system_info_is_available_only_by_kernel32_name_and_only_on_a_native_task() {
    let plan =
        crate::image::Plan::read(include_bytes!("../../../../tests/examples/hello.exe")).unwrap();
    let mut memory = Memory::new(&plan).unwrap();
    for (call, name) in QUERIES
        .into_iter()
        .zip(["GetSystemInfo", "GetNativeSystemInfo"])
    {
        let api = Api::parse(b"kErNeL32.DLL", name.as_bytes()).unwrap();
        assert_eq!(api.name(), name);
        assert_eq!(WinCall::from_import(api), call);
        assert_eq!(
            Api::parse(b"USER32.dll", name.as_bytes()),
            Err(Error::Import)
        );
        assert_eq!(
            platform::Console::default().windows(&mut memory, api, [0; 4], 0),
            Err(Error::Service)
        );
    }
}

#[test]
fn both_queries_use_the_callers_struct_layout_and_private_address_limits() {
    let out = LOW + PAGE - 11;
    for short in [true, false] {
        let mut engine = service();
        let mut host = User::new();
        host.processors = Some((5, 0x0009_06ea));
        assert_eq!(
            invoke_abi(&mut engine, &mut host, short, SetError, &[0xbeef]),
            Action::Resume(0)
        );
        for call in QUERIES {
            assert!(host.write(out - 1, &[0xa5; 50]));
            assert_eq!(
                invoke_abi(&mut engine, &mut host, short, call, &[out]),
                Action::Resume(0)
            );
            let expected: &[u32] = match (short, call) {
                (true, SystemInfo) => &[
                    0,
                    4096,
                    0x0020_0000,
                    0x09ff_ffff,
                    31,
                    5,
                    586,
                    65536,
                    0x9e0a_0006,
                ],
                (true, _) => &[
                    9,
                    4096,
                    0x0020_0000,
                    0x09ff_ffff,
                    31,
                    5,
                    8664,
                    65536,
                    0x9e0a_0006,
                ],
                (false, _) => &[
                    9,
                    4096,
                    0,
                    0x2800,
                    0x0bff_ffff,
                    0x2800,
                    31,
                    0,
                    5,
                    8664,
                    65536,
                    0x9e0a_0006,
                ],
            };
            let bytes: Vec<_> = expected.iter().flat_map(|n| n.to_le_bytes()).collect();
            assert_eq!(host.read(out, bytes.len()).unwrap(), bytes);
            assert_eq!(host.read(out - 1, 1).unwrap(), [0xa5]);
            assert_eq!(host.read(out + bytes.len() as u64, 1).unwrap(), [0xa5]);
        }
        assert_eq!(
            invoke_abi(&mut engine, &mut host, short, LastError, &[]),
            Action::Resume(0xbeef)
        );
        assert_eq!(host.allocations, 0);
        assert!(!engine.failed());
    }
}

#[test]
fn changes_in_online_count_and_extended_x86_families_reach_the_same_task() {
    let end = LOW + 4 * PAGE;
    for (short, width, words) in [(true, 4, 36), (false, 8, 48)] {
        let mut engine = service();
        let mut host = User::new();
        let out = end - words;
        for (count, signature, mask, level, revision) in [
            (1, 0x00a6_0f12, 1u64, 25u16, 0x6102u16),
            (8 * width, 0x009b_0517, u64::MAX, 5, 0x0107),
        ] {
            host.processors = Some((count, signature));
            for call in QUERIES {
                assert_eq!(
                    invoke_abi(&mut engine, &mut host, short, call, &[out]),
                    Action::Resume(0)
                );
                let mask_bytes = &mask.to_le_bytes()[..width as usize];
                assert_eq!(
                    host.read(end - 16 - u64::from(width), width as usize)
                        .unwrap(),
                    mask_bytes
                );
                assert_eq!(host.read(end - 16, 4).unwrap(), count.to_le_bytes());
                assert_eq!(host.read(end - 4, 2).unwrap(), level.to_le_bytes());
                assert_eq!(host.read(end - 2, 2).unwrap(), revision.to_le_bytes());
            }
        }
    }
}

#[test]
fn a_short_output_or_unavailable_topology_never_leaves_a_partial_system_info() {
    let end = LOW + 4 * PAGE;
    for (short, size, max) in [(true, 36, 32), (false, 48, 64)] {
        for call in QUERIES {
            let good = Some((1, 0x0009_06ea));
            let out = end - size;
            for (processors, dst, expected) in [
                (good, 0, Error::Address),
                (good, out + 1, Error::Address),
                (good, u64::MAX, Error::Address),
                (None, out, Error::Service),
                (Some((0, 0x0009_06ea)), out, Error::Service),
                (Some((max + 1, 0x0009_06ea)), out, Error::Service),
            ] {
                let mut engine = service();
                let mut host = User::new();
                host.processors = processors;
                assert!(host.write(end - 48, &[0x92; 48]));
                assert_eq!(
                    invoke_abi(&mut engine, &mut host, short, call, &[dst]),
                    Action::Exit(126)
                );
                assert_eq!(engine.error, Some(expected));
                assert_eq!(host.read(end - 48, 48).unwrap(), [0x92; 48]);
            }
        }
    }
}

#[test]
fn virtual_query_serializes_32_and_64_bit_records_without_padding_or_buffer_damage() {
    for short in [true, false] {
        let image = if short {
            include_bytes!("../../../../tests/examples/window32.exe").as_slice()
        } else {
            include_bytes!("../../../../tests/examples/window.exe").as_slice()
        };
        let task = Task::new("window.exe", image.to_vec(), &[])
            .unwrap()
            .with_window()
            .unwrap();
        let program = if short {
            task.native_ia32()
        } else {
            task.native_window()
        }
        .unwrap()
        .unwrap();
        let mut host = User::new();
        host.fixed = Some(program.address_space());
        host.windows = crate::native::WinHeap::for_program(&program);
        let base = host.windows.reserve(5 * PAGE).unwrap();
        host.windows
            .commit(base + 2 * PAGE, PAGE, |_, _| true)
            .unwrap();
        let at = base + 3 * PAGE - 1;
        let args = [Query, SetError, LastError];
        let stack = Stack::windows(b"query.exe\0", &args).unwrap();
        let mut engine = Services::windows(&stack, None, &args, None).unwrap();
        let target = LOW + PAGE - 11;
        let bytes: &[u32] = if short {
            &[0x04002000, 0x04000000, 4, 4096, 0x1000, 4, 0x20000]
        } else {
            &[
                0x04002000, 0x2800, 0x04000000, 0x2800, 4, 0, 4096, 0, 0x1000, 4, 0x20000, 0,
            ]
        };
        let expected: Vec<u8> = bytes.iter().flat_map(|i| i.to_le_bytes()).collect();
        let len = expected.len() as u64;
        let mut invoke = |host: &mut User, call, words: &[u64]| {
            invoke_abi(&mut engine, host, short, call, words)
        };
        let null = Action::Resume(0);
        assert_eq!(invoke(&mut host, SetError, &[0xabcd]), null);
        for n in [len, if short { len + 7 } else { (1u64 << 32) + 1 }] {
            assert!(host.write(target - 1, &[0xcc; 56]));
            assert_eq!(
                invoke(&mut host, Query, &[at, target, n]),
                Action::Resume(len)
            );
            assert_eq!(invoke(&mut host, LastError, &[]), Action::Resume(0xabcd));
            assert_eq!(host.read(target - 1, 1).unwrap(), [0xcc]);
            assert_eq!(host.read(target, len as usize).unwrap(), expected);
            assert_eq!(host.read(target + len, 1).unwrap(), [0xcc]);
        }
        let guard = LOW + 4 * PAGE;
        for (address, out, n, code) in [
            (at, target, len - 1, 24),
            (u64::MAX, target, len, 87),
            (at, guard - len + 1, len, 998),
            (at, 0, len, 998),
        ] {
            assert!(host.write(target, &[0xab; 48]));
            assert!(host.write(guard - 48, &[0x5b; 48]));
            assert_eq!(invoke(&mut host, Query, &[address, out, n]), null);
            assert_eq!(invoke(&mut host, LastError, &[]), Action::Resume(code));
            assert_eq!(host.read(target, 48).unwrap(), [0xab; 48]);
            assert_eq!(host.read(guard - 48, 48).unwrap(), [0x5b; 48]);
        }
        assert!(!engine.failed());
    }
}

#[test]
fn virtual_query_uses_only_the_stopped_process_map() {
    let plan =
        crate::image::Plan::read(include_bytes!("../../../../tests/examples/hello.exe")).unwrap();
    let mut mem = Memory::new(&plan).unwrap();
    let mut console = platform::Console::default();
    let api = Api::parse(b"KeRneL32.dll", b"VirtualQuery").unwrap();
    assert_eq!(api.name(), "VirtualQuery");
    assert_eq!(
        Api::parse(b"User32.dll", b"VirtualQuery"),
        Err(Error::Import)
    );
    assert_eq!(
        console.windows(&mut mem, api, [0, LOW, 48, 0], 0),
        Err(Error::Service)
    );
    let mut host = User::new();
    let mut memory = Memory::stopped(&mut host);
    assert_eq!(
        console.windows(&mut memory, api, [0, LOW, 48, 0], 0),
        Err(Error::Service)
    );
}
