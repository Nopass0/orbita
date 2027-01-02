//! Native command parameters, both with and without string imports.
use super::*;
use crate::native::STACK_SIZE;

fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[test]
fn file_only_launch_keeps_the_frame_constant_and_checks_every_reviewed_word() {
    let imports = [
        WinCall::Read,
        WinCall::OpenA,
        WinCall::Module,
        WinCall::Exit,
    ];
    let task = Task::new(
        "проба.exe",
        include_bytes!("../../../../tests/examples/reader.exe").to_vec(),
        &["поле 1", "", "кавычка\"", ""].map(String::from),
    )
    .unwrap();
    let args = "/pkg/проба.exe\0поле 1\0\0кавычка\"\0\0";
    let stack = Stack::windows(args.as_bytes(), &imports).unwrap();
    assert_eq!(stack.data(), &[0; 40]);
    assert_eq!(stack.pointer() % 16, 8);
    let mut services = Services::windows(&stack, Some(&task), &imports, None).unwrap();
    let mut host = User::new();
    let path = wide("C:\\проба.exe");
    assert_eq!(
        services.call(&mut host, WinCall::Module, [0, LOW, 64, 0], 0),
        Action::Resume(path.len() as u64 / 2 - 1)
    );
    assert_eq!(host.read(LOW, path.len()).unwrap(), path);
    assert_eq!(host.allocations, 0);
    for different in [
        "путь.exe\0поле 1\0\0кавычка\"\0\0",
        "проба.exe\0поле 1\0кавычка\"\0\0",
        "проба.exe\0поле 1\0\0кавычка\"\0",
    ] {
        let changed = Stack::windows(different.as_bytes(), &imports).unwrap();
        assert!(matches!(
            Services::windows(&changed, Some(&task), &imports, None),
            Err(Error::Changed)
        ));
    }
    for api in [WinCall::CommandA, WinCall::CommandW, WinCall::Argv] {
        assert!(matches!(
            Services::windows(&stack, None, &[api], None),
            Err(Error::Arguments)
        ));
    }
}

#[test]
fn long_literals_validate_limits_without_emitting_unused_strings() {
    let imports = [WinCall::OpenA];
    let mut args = b"/pkg/tool.exe\0".to_vec();
    for _ in 0..1024 {
        args.extend_from_slice("параметр с \"\0".as_bytes());
    }
    let stack = Stack::windows(&args, &imports).unwrap();
    assert_eq!(stack.data(), &[0; 40]);
    let mut words = stack.1.as_ref().unwrap().arguments();
    assert_eq!(words.next(), Some("tool.exe"));
    assert_eq!(words.filter(|s| *s == "параметр с \"").count(), 1024);
    args.push(0);
    assert!(matches!(
        Stack::windows(&args, &imports),
        Err(Error::Arguments)
    ));
    for bad in [b"\xff\0".as_slice(), b"/pkg/\0", b"x", &[0; 32769]] {
        assert!(matches!(
            Stack::windows(bad, &imports),
            Err(Error::Arguments)
        ));
    }
}

#[test]
fn command_line_is_not_rebuilt_and_user_edits_still_fail_the_argv_check() {
    let imports = [WinCall::CommandA, WinCall::CommandW, WinCall::Argv];
    let args = "/bin/тест.exe\0🚀\0две части\0\0строка\"\\\0";
    let stack = Stack::windows(args.as_bytes(), &imports)
        .unwrap()
        .at(LOW + 3 * PAGE - STACK_SIZE);
    let mut engine = Services::windows(&stack, None, &imports, None).unwrap();
    let mut host = User::new();
    assert!(host.write(stack.pointer(), stack.data()));
    let Action::Resume(a) = engine.call(&mut host, WinCall::CommandA, [0; 4], 0) else {
        panic!()
    };
    let Action::Resume(w) = engine.call(&mut host, WinCall::CommandW, [0; 4], 0) else {
        panic!()
    };
    let expected = ["тест.exe", "🚀", "две части", "", "строка\"\\"].map(String::from);
    let line = crate::memory::windows_line(&expected);
    assert_eq!(host.read(a, line.len()).unwrap(), line.as_bytes());
    let wide_line = wide(&line);
    assert_eq!(host.read(w, wide_line.len()).unwrap(), wide_line);
    let dest = LOW + PAGE;
    assert_eq!(
        engine.call(&mut host, WinCall::Argv, [w, dest, 0, 0], 0),
        Action::Resume(LOW)
    );
    let mem = Memory::stopped(&mut host);
    assert_eq!(mem.number(dest, 4), Ok(expected.len() as u64));
    for (index, value) in expected.iter().enumerate() {
        let ptr = mem.number(LOW + index as u64 * 8, 8).unwrap();
        let text = wide(value);
        assert_eq!(mem.read(ptr, text.len()).unwrap(), text);
    }
    assert_eq!(mem.number(LOW + expected.len() as u64 * 8, 8), Ok(0));
    assert!(host.write(w + wide_line.len() as u64 - 2, &[1, 0]));
    assert_eq!(
        engine.call(&mut host, WinCall::Argv, [w, dest, 0, 0], 0),
        Action::Exit(126)
    );
    assert_eq!(engine.error, Some(Error::Service));
    assert_eq!(host.allocations, 1);
}

#[test]
fn both_abis_free_only_the_exact_live_argv_block_and_allow_retry() {
    use WinCall::*;
    let imports = [CommandW, Argv, LocalFree, Release, LastError];
    let stack = Stack::windows("reader.exe\0data Отчёт.txt\0".as_bytes(), &imports)
        .unwrap()
        .at(LOW + 3 * PAGE - STACK_SIZE);
    for ia32 in [false, true] {
        let mut engine = Services::windows(&stack, None, &imports, None).unwrap();
        let mut host = User::new();
        assert!(host.write(stack.pointer(), stack.data()));
        let mut call =
            |host: &mut User, api, args: &[u64]| invoke_abi(&mut engine, host, ia32, api, args);
        let Action::Resume(line) = call(&mut host, CommandW, &[]) else {
            panic!()
        };
        let original = wide("reader.exe \"data Отчёт.txt\"");
        assert_eq!(host.read(line, original.len()).unwrap(), original);
        let count = LOW + PAGE;
        assert_eq!(call(&mut host, Argv, &[line, count]), Action::Resume(LOW));
        let word = if ia32 { 4 } else { 8 };
        let mem = Memory::stopped(&mut host);
        assert_eq!(mem.number(count, 4), Ok(2));
        let name = mem.number(LOW + word as u64, word).unwrap();
        let text = wide("data Отчёт.txt");
        assert_eq!(mem.read(name, text.len()).unwrap(), text);
        assert_eq!(call(&mut host, LocalFree, &[0]), Action::Resume(0));
        assert_eq!(call(&mut host, LocalFree, &[name]), Action::Resume(name));
        assert_eq!(call(&mut host, LastError, &[]), Action::Resume(6));
        assert_eq!(
            call(&mut host, Release, &[LOW, 0, 0x8000]),
            Action::Resume(0)
        );
        assert_eq!(call(&mut host, LastError, &[]), Action::Resume(487));
        assert_eq!(host.release_attempts, 0);
        assert_eq!(call(&mut host, LocalFree, &[LOW]), Action::Resume(LOW));
        assert_eq!(host.release_attempts, 1);
        assert_eq!(host.read(name, text.len()).unwrap(), text);
        host.can_release = true;
        assert_eq!(call(&mut host, LocalFree, &[LOW]), Action::Resume(0));
        assert_eq!(host.release_attempts, 2);
        assert_eq!(host.allocations, 0);
        // A later VirtualAlloc may reuse the same address. The old argv
        // handle must not free the new allocation.
        assert_eq!(host.allocate(8), Some(LOW));
        assert_eq!(call(&mut host, LocalFree, &[LOW]), Action::Resume(LOW));
        assert_eq!(host.release_attempts, 2);
        assert_eq!(host.allocations, 1);
        assert_eq!(
            call(&mut host, Release, &[LOW, 0, 0x8000]),
            Action::Resume(1)
        );
        assert_eq!(host.allocations, 0);
    }
}

#[test]
fn module_paths_share_the_basename_without_splitting_utf8_or_utf16() {
    let narrow = "C:\\🪐.exe\0".as_bytes();
    let wide_name = wide("C:\\🪐.exe");
    let root = wide("C:\\");
    for word in [4, 8] {
        for route in [
            &[WinCall::ModuleA][..],
            &[WinCall::Module][..],
            &[WinCall::ModuleA, WinCall::Module][..],
        ] {
            let mut imports = route.to_vec();
            imports.push(WinCall::LastError);
            let stack = Stack::windows("/pkg/private/🪐.exe\0".as_bytes(), &imports).unwrap();
            assert_eq!(stack.data(), &[0; 40]);
            let mut services = Services::windows(&stack, None, &imports, None).unwrap();
            let mut host = User::new();
            let sp = LOW + 2 * PAGE;
            let buffer = LOW + PAGE;
            let mut invoke = |host: &mut User, api, args: [u64; 4]| {
                if word == 4 {
                    for (i, arg) in args.into_iter().enumerate() {
                        assert!(host.write(sp + 4 * (1 + i as u64), &(arg as u32).to_le_bytes()));
                    }
                    services.call32(host, api, sp)
                } else {
                    services.call(host, api, args, sp)
                }
            };
            for &api in route {
                let (path, prefix, unit) = if api == WinCall::ModuleA {
                    (narrow, b"C:\\\0".as_slice(), 1)
                } else {
                    (wide_name.as_slice(), root.as_slice(), 2)
                };
                let capacity = (path.len() / unit) as u64;
                assert!(host.write(buffer, &[0x5a; 40]));
                assert_eq!(
                    invoke(&mut host, api, [1, buffer, capacity, 0]),
                    Action::Resume(0)
                );
                assert_eq!(
                    invoke(&mut host, WinCall::LastError, [0; 4]),
                    Action::Resume(126)
                );
                assert_eq!(invoke(&mut host, api, [0, buffer, 0, 0]), Action::Resume(0));
                assert_eq!(
                    invoke(&mut host, WinCall::LastError, [0; 4]),
                    Action::Resume(122)
                );
                assert_eq!(host.read(buffer, 40).unwrap(), &[0x5a; 40]);
                assert_eq!(invoke(&mut host, api, [0, buffer, 5, 0]), Action::Resume(5));
                assert_eq!(
                    invoke(&mut host, WinCall::LastError, [0; 4]),
                    Action::Resume(122)
                );
                assert_eq!(host.read(buffer, prefix.len()).unwrap(), prefix);
                assert_eq!(
                    host.read(buffer + prefix.len() as u64, 2).unwrap(),
                    &[0x5a; 2]
                );
                assert_eq!(
                    invoke(&mut host, api, [0, buffer, capacity, 0]),
                    Action::Resume(capacity - 1)
                );
                assert_eq!(host.read(buffer, path.len()).unwrap(), path);
                assert_eq!(
                    host.read(buffer + path.len() as u64, 2).unwrap(),
                    &[0x5a; 2]
                );
            }
            assert_eq!(host.allocations, 0);
        }
    }
}

#[test]
fn only_imported_lines_are_present_and_a_missing_encoding_cannot_be_bound() {
    use WinCall::{Argv, CommandA, CommandW};
    let command = "run.exe \"путь 🪐\" \"\"";
    let bytes = alloc::format!("{command}\0");
    let utf16 = wide(command);
    for (imports, has_a, has_w) in [
        (&[CommandA][..], true, false),
        (&[CommandW][..], false, true),
        (&[Argv][..], false, true),
        (&[CommandW, Argv][..], false, true),
        (&[CommandA, Argv][..], true, true),
        (&[CommandA, CommandW][..], true, true),
    ] {
        let stack = Stack::windows("/pkg/run.exe\0путь 🪐\0\0".as_bytes(), imports)
            .unwrap()
            .at(LOW + 4 * PAGE - STACK_SIZE);
        let mut expected = vec![0; 40];
        if has_a {
            expected.extend_from_slice(bytes.as_bytes());
        }
        expected.resize(expected.len().next_multiple_of(2), 0);
        let start_w = expected.len() as u64;
        if has_w {
            expected.extend_from_slice(&utf16);
        }
        expected.resize(40 + (expected.len() - 40).next_multiple_of(16), 0);
        assert_eq!(stack.data(), expected);
        assert_eq!(stack.pointer() % 16, 8);
        let mut host = User::new();
        assert!(host.write(stack.pointer(), stack.data()));
        let mut services = Services::windows(&stack, None, imports, None).unwrap();
        for (call, present, start) in [(CommandA, has_a, 40), (CommandW, has_w, start_w)] {
            if imports.contains(&call) {
                assert_eq!(
                    services.call(&mut host, call, [0; 4], 0),
                    Action::Resume(stack.pointer() + start)
                );
            }
            if !present {
                assert!(matches!(
                    Services::windows(&stack, None, &[call], None),
                    Err(Error::Arguments)
                ));
            }
        }
        if !has_w {
            assert!(matches!(
                Services::windows(&stack, None, &[Argv], None),
                Err(Error::Arguments)
            ));
        }
        assert_eq!(host.allocations, 0);
    }
}

#[test]
fn tabs_are_quoted_in_both_lines_and_preserved_in_argv() {
    let words = ["run.exe", "два\tслова", "\t", "a\t\\", "\tкрай\t", ""];
    let expected = "run.exe \"два\tслова\" \"\t\" \"a\t\\\\\" \"\tкрай\t\" \"\"";
    let imports = [WinCall::CommandA, WinCall::CommandW, WinCall::Argv];
    let args = alloc::format!("/pkg/{}\0", words.join("\0"));
    let stack = Stack::windows(args.as_bytes(), &imports)
        .unwrap()
        .at(LOW + 3 * PAGE - STACK_SIZE);
    let mut engine = Services::windows(&stack, None, &imports, None).unwrap();
    let mut host = User::new();
    assert!(host.write(stack.pointer(), stack.data()));
    let Action::Resume(a) = engine.call(&mut host, WinCall::CommandA, [0; 4], 0) else {
        panic!()
    };
    let Action::Resume(w) = engine.call(&mut host, WinCall::CommandW, [0; 4], 0) else {
        panic!()
    };
    let narrow = alloc::format!("{expected}\0");
    assert_eq!(host.read(a, narrow.len()).unwrap(), narrow.as_bytes());
    let utf16 = wide(expected);
    assert_eq!(host.read(w, utf16.len()).unwrap(), utf16);
    let count = LOW + PAGE;
    assert_eq!(
        engine.call(&mut host, WinCall::Argv, [w, count, 0, 0], 0),
        Action::Resume(LOW)
    );
    let mem = Memory::stopped(&mut host);
    assert_eq!(mem.number(count, 4), Ok(words.len() as u64));
    for (index, word) in words.iter().enumerate() {
        let ptr = mem.number(LOW + index as u64 * 8, 8).unwrap();
        let bytes = wide(word);
        assert_eq!(mem.read(ptr, bytes.len()).unwrap(), bytes);
    }
    assert_eq!(mem.number(LOW + words.len() as u64 * 8, 8), Ok(0));
    // A reviewed task still rejects control characters before encoding.
    assert!(matches!(
        Task::new("run.exe", Vec::new(), &[String::from("x\ty")]),
        Err(Error::Arguments)
    ));
}

#[test]
fn exact_sizes_include_escaped_quotes_and_trailing_slashes_at_both_input_limits() {
    let imports = [WinCall::CommandA, WinCall::CommandW];
    let mut args = String::from("/pkg/run.exe\0");
    args.push_str(&"\0".repeat(1023));
    args.push_str("a\\\"🪐\t");
    let tail = 32768 - args.len() - 1;
    args.push_str(&"\\".repeat(tail));
    args.push('\0');
    let stack = Stack::windows(args.as_bytes(), &imports).unwrap();
    let params = stack.1.as_ref().unwrap();
    assert_eq!(params.word_count, 1025);
    assert_eq!(
        usize::from(params.literal_units),
        args["/pkg/".len()..].encode_utf16().count()
    );
    let command = alloc::format!(
        "run.exe{} \"a{}\"🪐\t{}\"",
        " \"\"".repeat(1023),
        "\\".repeat(3),
        "\\".repeat(2 * tail),
    );
    let mut expected = vec![0; 40];
    expected.extend_from_slice(command.as_bytes());
    expected.push(0);
    expected.resize(expected.len().next_multiple_of(2), 0);
    expected.extend_from_slice(&wide(&command));
    expected.resize(40 + (expected.len() - 40).next_multiple_of(16), 0);
    assert_eq!(stack.data().len(), expected.len());
    assert!(stack.data() == expected);

    // One extra byte or one more argument still fails before encoding.
    args.insert(args.len() - 1, 'x');
    assert!(matches!(
        Stack::windows(args.as_bytes(), &imports),
        Err(Error::Arguments)
    ));
    args.remove(args.len() - 2);
    args.replace_range(args.len() - 2..args.len() - 1, "\0");
    assert!(matches!(
        Stack::windows(args.as_bytes(), &imports),
        Err(Error::Arguments)
    ));
}
