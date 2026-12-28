use super::*;
use crate::{
    native::{Console, Program, ia32},
    platform::Api,
};
use WinCall::*;

const CLOCKS: [WinCall; 5] = [
    PerformanceCounter,
    PerformanceFrequency,
    TickCount,
    TickCount64,
    SystemFileTime,
];

fn clock_service() -> Services {
    let imports = [CLOCKS.as_slice(), &[LastError, SetError]].concat();
    let stack = Stack::windows(b"clock.exe\0", &imports).unwrap();
    Services::windows(&stack, None, &imports, None).unwrap()
}

#[test]
fn kernel32_names_and_ia32_stack_cleanup_match_the_wire_contract() {
    let names = [
        "QueryPerformanceCounter",
        "QueryPerformanceFrequency",
        "GetTickCount",
        "GetTickCount64",
        "GetSystemTimeAsFileTime",
    ];
    let code = ia32::gates(&CLOCKS);
    for (i, (call, name)) in CLOCKS.into_iter().zip(names).enumerate() {
        assert_eq!(call as usize, 79 + i);
        let api = Api::parse(b"KeRnEl32.DlL", name.as_bytes()).unwrap();
        assert_eq!(api.name(), name);
        assert_eq!(WinCall::from_import(api), call);
        assert_eq!(
            Api::parse(b"USER32.dll", name.as_bytes()),
            Err(Error::Import)
        );
        assert_eq!(
            Api::parse(b"kernel32.dll", name.to_ascii_lowercase().as_bytes()),
            Err(Error::Import)
        );
        let start = i * ia32::STRIDE as usize + ia32::RETURN as usize;
        assert_eq!(&code[start..start + 3], &[0xc2, [4, 4, 0, 0, 4][i], 0]);
    }
    // Only the native OS can supply timestamps.
    let plan =
        crate::image::Plan::read(include_bytes!("../../../../tests/examples/hello.exe")).unwrap();
    let mut memory = Memory::new(&plan).unwrap();
    for call in CLOCKS {
        assert_eq!(
            platform::Console::default().windows(&mut memory, call.api(), [0; 4], 0),
            Err(Error::Service)
        );
    }
}

#[test]
fn elapsed_time_uses_a_single_scale_across_dword_wrap_without_an_rtc() {
    let out = LOW + PAGE - 3;
    for short in [false, true] {
        let mut engine = clock_service();
        let mut host = User::new();
        let invoke = |engine: &mut Services, host: &mut User, call, args: &[u64]| {
            invoke_abi(engine, host, short, call, args)
        };
        assert_eq!(
            invoke(&mut engine, &mut host, SetError, &[0xbeef]),
            Action::Resume(0)
        );
        let wrap = (1u64 << 32) * 1_000_000;
        for now in [
            0,
            99,
            100,
            999_999,
            1_000_000,
            wrap - 1,
            wrap,
            wrap + 1_000_000,
            u64::MAX,
        ] {
            host.now = now;
            let millis = now / 1_000_000;
            assert_eq!(
                invoke(&mut engine, &mut host, TickCount64, &[]),
                Action::Resume(millis)
            );
            assert_eq!(
                invoke(&mut engine, &mut host, TickCount, &[]),
                Action::Resume(millis & 0xffff_ffff)
            );
            for (call, value) in [
                (PerformanceFrequency, 10_000_000),
                (PerformanceCounter, now / 100),
            ] {
                assert!(host.write(out - 1, &[0xa5; 10]));
                assert_eq!(
                    invoke(&mut engine, &mut host, call, &[out]),
                    Action::Resume(1)
                );
                assert_eq!(host.read(out, 8).unwrap(), value.to_le_bytes());
                assert_eq!(host.read(out - 1, 1).unwrap(), [0xa5]);
                assert_eq!(host.read(out + 8, 1).unwrap(), [0xa5]);
            }
        }
        assert_eq!(
            invoke(&mut engine, &mut host, LastError, &[]),
            Action::Resume(0xbeef)
        );
        assert_eq!(host.allocations, 0);
        assert!(!engine.failed());
    }
}

#[test]
fn utc_epoch_fraction_and_missing_wall_clock_are_distinct_from_elapsed_time() {
    let end = LOW + 4 * PAGE;
    for short in [false, true] {
        let mut engine = clock_service();
        let mut host = User::new();
        host.now = 987_654_321;
        for (utc, filetime) in [
            (0, 116_444_736_000_000_000u64),
            (99, 116_444_736_000_000_000),
            (100, 116_444_736_000_000_001),
            (1_704_067_200_123_456_789, 133_485_408_001_234_567),
            (u64::MAX, 300_912_176_737_095_516),
        ] {
            host.utc = Some(utc);
            assert_eq!(
                invoke_abi(&mut engine, &mut host, short, SystemFileTime, &[end - 8]),
                Action::Resume(0)
            );
            assert_eq!(host.read(end - 8, 8).unwrap(), filetime.to_le_bytes());
        }
        host.utc = None;
        assert!(host.write(end - 8, &[0x5a; 8]));
        assert_eq!(
            invoke_abi(&mut engine, &mut host, short, SystemFileTime, &[end - 8]),
            Action::Exit(126)
        );
        assert_eq!(host.read(end - 8, 8).unwrap(), [0x5a; 8]);
        assert_eq!(engine.error, Some(Error::Service));
    }
}

#[test]
fn no_partial_large_integer_or_filetime_store_on_bad_arguments() {
    let end = LOW + 4 * PAGE;
    for short in [false, true] {
        for call in [PerformanceFrequency, PerformanceCounter, SystemFileTime] {
            for out in [0, end - 7, u64::MAX, LOW + (1 << 32)] {
                if short && out == LOW + (1 << 32) {
                    continue; // This is a Win64-only address.
                }
                let mut engine = clock_service();
                let mut host = User::new();
                host.utc = Some(0);
                assert!(host.write(end - 8, &[0x6b; 8]));
                assert_eq!(
                    invoke_abi(&mut engine, &mut host, short, call, &[out]),
                    Action::Exit(126)
                );
                assert_eq!(engine.error, Some(Error::Address));
                assert_eq!(host.read(end - 8, 8).unwrap(), [0x6b; 8]);
                assert_eq!(host.read(LOW, 8).unwrap(), [0; 8]);
            }
            let mut engine = clock_service();
            assert_eq!(
                engine.call32(&mut User::new(), call, end - 4),
                Action::Exit(126)
            );
            assert_eq!(engine.error, Some(Error::Address));
        }
    }
}

// Use the spare greeting bytes in .rdata as an IMAGE_IMPORT_BY_NAME
// record. Only the import plan is exercised. Never run the modified code.
fn sample(short: bool) -> Vec<u8> {
    let (source, width, iat) = if short {
        (
            include_bytes!("../../../../tests/examples/hello32.exe").as_slice(),
            4,
            0x68,
        )
    } else {
        (
            include_bytes!("../../../../tests/examples/hello.exe").as_slice(),
            8,
            0x78,
        )
    };
    let mut bytes = source.to_vec();
    let section = &mut bytes[0x600..];
    assert!(section.starts_with(b"Hello from Windows"));
    let name = b"\0\0GetTickCount64\0";
    section[..name.len()].copy_from_slice(name);
    for table in [0x58, iat] {
        section[table + width..table + 2 * width]
            .copy_from_slice(&0x2000u64.to_le_bytes()[..width]);
    }
    bytes
}

#[test]
fn tick64_reaches_checked_pe_and_orbimg_gates_and_returns_edx_eax_only_on_pe32() {
    for short in [false, true] {
        let source = sample(short);
        let info = crate::windows::inspect(&source, |_| {}).unwrap();
        assert_eq!((info.known, info.imports), (3, 3));
        let mut images = vec![source];
        if !short {
            images.push(image::import(&images[0]).unwrap());
        }
        for bytes in images {
            let task = Task::new("clock.exe", bytes.clone(), &[]).unwrap();
            let program = if short {
                task.native_ia32().unwrap().unwrap()
            } else {
                Program::parse(&bytes).unwrap()
            };
            assert_eq!(program.imports(), &[Exit, TickCount64, Write]);
            let mut console = Console::new(&program, 1, 1, 1);
            let stack = program.stack(b"clock.exe\0", b"", 0, 0, None).unwrap();
            console.bind_windows(&stack, Some(&task)).unwrap();
            let mut host = User::new();
            let millis: u64 = 0x123_4567_89ab;
            host.now = millis * 1_000_000 + 999_999;
            let pc = program.gate_return(1).unwrap();
            assert_eq!(
                console.windows(&mut host, 1, pc + 1, LOW, [0; 4]),
                Action::Exit(126)
            );
            assert_eq!(
                console.windows(&mut host, 0, pc, LOW, [0; 4]),
                Action::Exit(126)
            );
            let Action::Resume(value) = console.windows(&mut host, 1, pc, LOW, [u64::MAX; 4])
            else {
                panic!("tick count rejected");
            };
            assert_eq!(value, millis);
            let expected = if short {
                (0x4567_89ab, 0x123)
            } else {
                (millis, 77)
            };
            assert_eq!(console.result_registers(1, value, 77), expected);
            assert_eq!(console.result_registers(2, 1, 77), (1, 77));
            assert_eq!(console.result_registers(u64::MAX, 1, 77), (1, 77));
        }
    }
}

#[test]
fn windows_can_read_elapsed_time_only_after_the_ordinary_gui_binding() {
    for (source, short) in [
        (
            include_bytes!("../../../../tests/examples/window.exe").as_slice(),
            false,
        ),
        (
            include_bytes!("../../../../tests/examples/window32.exe").as_slice(),
            true,
        ),
    ] {
        // Same-size import name, unchanged USER32 descriptor. Inspect and
        // dispatch through the plan only. No modified machine code runs.
        let mut bytes = source.to_vec();
        let name = b"GetStdHandle\0";
        let pos = bytes.windows(name.len()).position(|s| s == name).unwrap();
        bytes[pos..pos + name.len()].copy_from_slice(b"GetTickCount\0");
        let task = Task::new("window.exe", bytes, &[]).unwrap();
        assert!(task.inspect().unwrap().requires_window());
        assert!(task.native_window().is_none());
        if short {
            assert!(matches!(
                task.native_ia32(),
                Some(Err(Error::WindowRequired))
            ));
        }
        let task = task.with_window().unwrap();
        let program = if short {
            task.native_ia32().unwrap().unwrap()
        } else {
            task.native_window().unwrap().unwrap()
        };
        assert!(program.imports().contains(&Message));
        let index = program
            .imports()
            .iter()
            .position(|&call| call == TickCount)
            .unwrap() as u64;
        let pc = program.gate_return(index).unwrap();
        let stack = program.stack(b"window.exe\0", b"", 0, 0, None).unwrap();
        let mut console = Console::new(&program, 4, 0, 0);
        assert_eq!(
            console.bind_windows(&stack, None),
            Err(Error::WindowRequired)
        );
        console.bind_windows(&stack, Some(&task)).unwrap();
        let mut host = User::new();
        host.now = 16_666_666;
        assert_eq!(
            console.windows(&mut host, index, pc, LOW, [0; 4]),
            Action::Resume(16)
        );
        assert!(console.question().is_none());
    }
}
