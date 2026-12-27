use super::*;

const LINUX: &[u8] = include_bytes!("../tests/examples/hello.elf");
const WINDOWS: &[u8] = include_bytes!("../tests/examples/hello.exe");
const WIN32: &[u8] = include_bytes!("../tests/examples/hello32.exe");

#[test]
fn gnu_static_elf_entry_stack_arguments_and_exit() {
    let task = Task::new("hello", LINUX.to_vec(), &[String::from(" · Orbita")]).unwrap();
    let info = task.inspect().unwrap();
    assert_eq!(info.platform, Platform::Linux);
    assert!(info.imports.is_empty());
    assert!(info.regions >= 2);
    assert!(info.mapped <= MAX_IMAGE);
    let out = task.run().unwrap();
    assert_eq!(out.stdout, "Hello from Linux · Orbita\n");
    assert_eq!(out.stderr, "");
    assert_eq!(out.code, 23);
    assert!(out.instructions > 20);
}

#[test]
fn both_windows_abis_read_only_the_selected_document_in_multiple_calls() {
    let text = "Данные Orbita · строка с UTF-8\r\n".repeat(3);
    for exe in [
        include_bytes!("../tests/examples/reader32.exe").as_slice(),
        include_bytes!("../tests/examples/reader.exe").as_slice(),
    ] {
        let task = Task::new("reader.exe", exe.to_vec(), &[]).unwrap();
        let denied = task.clone().run().unwrap();
        assert_eq!(denied.code, 2);
        assert!(denied.stdout.is_empty());
        let wrong = task
            .clone()
            .with_input("other.txt", text.as_bytes().to_vec())
            .unwrap();
        assert_eq!(wrong.run().unwrap().code, 2);
        let open = task
            .with_input("note.txt", text.as_bytes().to_vec())
            .unwrap();
        let out = open.run().unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, text);
    }
}

#[test]
fn both_pe_machines_decode_the_iat_and_use_the_executables_own_return_code() {
    for (bytes, bits) in [(WIN32, 32), (WINDOWS, 64)] {
        let task = Task::new("same.exe", bytes.to_vec(), &[]).unwrap();
        let info = task.inspect().unwrap();
        assert_eq!(info.bits, bits);
        assert_eq!(
            info.title(),
            if bits == 32 {
                "Windows · PE32"
            } else {
                "Windows · PE32+"
            }
        );
        let out = task.run().unwrap();
        assert_eq!(
            (out.stdout.as_str(), out.stderr.as_str(), out.code),
            ("Hello from Windows\r\n", "", 27)
        );
    }
}

#[test]
fn machine_and_optional_header_must_agree() {
    for (bytes, wrong) in [(WIN32, 0x8664_u16), (WINDOWS, 0x14c)] {
        let mut file = bytes.to_vec();
        let at = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize + 4;
        file[at..at + 2].copy_from_slice(&wrong.to_le_bytes());
        assert!(matches!(image::Plan::read(&file), Err(Error::Architecture)));
    }
}

#[test]
fn x86_addresses_are_bounded_and_guest_words_cross_pages_without_aliasing() {
    let plan = image::Plan::read(WIN32).unwrap();
    let mut mem = memory::Memory::new(&plan).unwrap();
    let (mut sp, narrow, unicode) = mem.windows(&["sample.exe".into(), "тест".into()]).unwrap();
    let heap = mem.allocate(4096).unwrap();
    let sparse = mem.virtual_alloc(8192).unwrap() + 4094;
    for p in [sp, narrow, unicode, heap, sparse] {
        assert!(p < 1 << 31);
        assert_eq!(mem.number(p | 1 << 32, 4), Err(Error::Address));
    }
    mem.push(&mut sp, 12345).unwrap();
    assert_eq!(mem.pop(&mut sp).unwrap(), 12345);
    for addr in [sp, heap, sparse] {
        mem.store(addr, 4, 0x1234_abcd).unwrap();
        assert_eq!(mem.number(addr, 4).unwrap(), 0x1234_abcd);
    }
    assert!(mem.virtual_free(sparse - 4094));
    assert_eq!(mem.number(sparse, 4), Err(Error::Address));
}

#[test]
fn rust_win64_console_imports_and_exit() {
    let task = Task::new("hello.exe", WINDOWS.to_vec(), &[]).unwrap();
    let info = task.inspect().unwrap();
    assert_eq!(info.platform, Platform::Windows);
    assert_eq!(info.imports.len(), 3);
    for name in ["GetStdHandle", "WriteFile", "ExitProcess"] {
        assert!(info.imports.contains(&name));
    }
    let out = task.run().unwrap();
    assert_eq!(out.stdout, "Hello from Windows\r\n");
    assert_eq!(out.stderr, "");
    assert_eq!(out.code, 27);
    assert!(out.instructions > 10);
}

#[test]
fn cancellation_and_budget_do_not_return_partial_output() {
    for bytes in [LINUX, WINDOWS, WIN32] {
        let task = Task::new("test", bytes.to_vec(), &[]).unwrap();
        assert_eq!(task.clone().execute(1), Err(Error::Budget));
        task.cancellation().cancel();
        assert_eq!(task.run(), Err(Error::Cancelled));
    }
}

#[test]
fn mapped_code_is_read_only_stack_is_not_executable() {
    for bytes in [LINUX, WINDOWS, WIN32] {
        let plan = image::Plan::read(bytes).unwrap();
        let mut mem = memory::Memory::new(&plan).unwrap();
        assert!(mem.fetch(plan.entry).is_ok());
        assert_eq!(mem.write(plan.entry, &[0]), Err(Error::Address));
        assert_eq!(mem.fetch(memory::STACK_BASE), Err(Error::Address));
        assert_eq!(mem.store(memory::STACK_TOP - 1, 2, 0), Err(Error::Address));
        assert_eq!(mem.fetch(u64::MAX), Err(Error::Address));
    }
}

#[test]
fn reject_truncated_input_and_nonliteral_arguments() {
    for bytes in [LINUX, WINDOWS, WIN32] {
        for n in [0, 1, 2, 4, 16, 32, 63] {
            assert!(image::Plan::read(&bytes[..n]).is_err())
        }
    }
    assert!(Task::new("hello", LINUX.to_vec(), &[String::from("a\nb")]).is_err());
    assert!(Task::new("../test", LINUX.to_vec(), &[]).is_err());
    assert!(Task::new("hello", LINUX.to_vec(), &[String::from("a").repeat(513)]).is_err());
    assert!(candidate("Downloads/Test.EXE"));
    assert!(!candidate("Downloads/Test.Elf"));
    assert!(candidate("Downloads/Test.OrbImg"));
    assert!(!candidate("Downloads/Test.exe.log"));
}

#[test]
fn linux_heap_is_private_zero_filled_bounded_and_non_executable() {
    let plan = image::Plan::read(LINUX).unwrap();
    let mut mem = memory::Memory::new(&plan).unwrap();
    let base = mem.allocate(17).unwrap();
    assert_eq!(mem.read(base, 17).unwrap(), &[0; 17]);
    assert!(mem.fetch(base).is_err());
    mem.store(base, 8, 0x44332211).unwrap();
    assert_eq!(mem.number(base, 4).unwrap(), 0x44332211);
    assert!(mem.release(plan.entry, 4096).is_err());
    assert!(mem.release(memory::STACK_BASE, 4096).is_err());
    assert!(mem.release(base + 4, 17).is_err());
    assert!(mem.release(base, 8192).is_err());
    mem.release(base, 17).unwrap();
    assert!(mem.read(base, 1).is_err());
    assert!(mem.allocate(u64::MAX).is_err());
    let _ = mem.allocate(256 * 1024 - 4096).unwrap();
    assert_eq!(mem.allocate(1), Err(Error::Limit));
}

#[test]
fn console_streams_cannot_acquire_a_file_mapping_or_an_executable_buffer() {
    use platform::{Console, Reply};
    let plan = image::Plan::read(LINUX).unwrap();
    let mut mem = memory::Memory::new(&plan).unwrap();
    let mut console = Console::default();
    for args in [
        [0, 4096, 7, 0x22, 0, 0],
        [0, 4096, 3, 0x22, 7, 0],
        [0, 4096, 3, 2, 0, 0],
        [2, 4096, 3, 0x22, 0, 0],
    ] {
        assert_eq!(console.linux(&mut mem, 9, args), Err(Error::Service));
    }
    assert_eq!(
        console.linux(&mut mem, 9, [0, 4096, 3, 0x22, u64::MAX, 0]),
        Ok(Reply::Value(memory::HEAP_BASE))
    );
    assert_eq!(
        console.linux(&mut mem, 16, [1, 0x5401, 0, 0, 0, 0]),
        Ok(Reply::Value((-25i64) as u64))
    );
    assert_eq!(
        console.linux(&mut mem, 3, [1, 0, 0, 0, 0, 0]),
        Ok(Reply::Value(0))
    );
    assert_eq!(
        console.linux(&mut mem, 1, [1, 0, 0, 0, 0, 0]),
        Err(Error::Service)
    );
}

#[cfg(feature = "storage")]
#[test]
fn review_requires_a_regular_file_without_symlinks_in_its_home_path() {
    use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
    let block = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        2048,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.create_dir_all("/home/user/bin").unwrap();
    fs.replace_file_path("/home/user/bin/greeting", &native::image::import(LINUX).unwrap())
        .unwrap();
    fs.create_symlink_path("/home/user/link", "/home/user/bin")
        .unwrap();
    fs.create_symlink_path("/home/user/hello", "/home/user/bin/greeting")
        .unwrap();
    for path in [
        "/home/user/link/greeting",
        "/home/user/hello",
        "/home/user/bin",
        "/home/user/bin/../hello",
        "/home/user/bin//greeting",
        "/etc/name",
        "https://example.org/path.exe",
    ] {
        assert!(
            matches!(storage::snapshot(&fs, path, &[]), Err(Error::Storage)),
            "{path}"
        );
    }
    let task = storage::snapshot(&fs, "/home/user/bin/greeting", &[]).unwrap();
    fs.replace_file_path("/home/user/input", &alloc::vec![0;MAX_INPUT+1])
        .unwrap();
    assert!(matches!(
        storage::with_stdin(&fs, task.clone(), "/home/user/input"),
        Err(Error::Limit)
    ));
    assert!(matches!(
        storage::with_stdin(&fs, task.clone(), "/home/user/hello"),
        Err(Error::Storage)
    ));
    let windows = Task::new("hello.exe", WINDOWS.to_vec(), &[]).unwrap();
    assert!(matches!(
        storage::with_input(&fs, windows.clone(), "/home/user/input"),
        Err(Error::Limit)
    ));
    for forbidden in [
        "/home/user/link/greeting",
        "/home/user/hello",
        "/home/user/bin",
        "/home/user/bin//greeting",
        "/etc/name",
    ] {
        assert!(matches!(
            storage::with_input(&fs, windows.clone(), forbidden),
            Err(Error::Storage)
        ));
    }
    fs.replace_file_path("/home/user/input", b"original")
        .unwrap();
    let named = storage::with_input(&fs, windows, "/home/user/input").unwrap();
    let fed = storage::with_stdin(&fs, task, "/home/user/input").unwrap();
    fs.replace_file_path("/home/user/input", b"changed")
        .unwrap();
    assert_eq!(fed.stdin.unwrap().as_slice(), b"original");
    let selected = named.selected.unwrap();
    assert_eq!(
        (selected.name.as_str(), selected.data.as_slice()),
        ("input", b"original".as_slice())
    );
    assert_eq!(
        storage::snapshot(&fs, "/home/user/bin/greeting", &[])
            .unwrap()
            .name(),
        "greeting"
    )
}

#[test]
fn explicit_standard_input_is_bounded_read_only_and_exhaustible() {
    use platform::{Api, Console, Reply};
    let bytes = alloc::vec![0xff, 0x00, b'A'];
    let task = Task::new("x", LINUX.to_vec(), &[])
        .unwrap()
        .with_stdin(bytes.clone())
        .unwrap();
    assert!(matches!(
        task.clone().with_stdin(alloc::vec![0;MAX_INPUT+1]),
        Err(Error::Limit)
    ));
    let plan = image::Plan::read(LINUX).unwrap();
    let mut mem = memory::Memory::new(&plan).unwrap();
    let mut console = Console::default();
    let p = memory::STACK_BASE;
    assert_eq!(
        console.linux(&mut mem, 0, [0, p, 2, 0, 0, 0]),
        Ok(Reply::Value(0))
    );
    console.stdin = task.stdin.clone();
    assert_eq!(
        console.linux(&mut mem, 0, [1, p, 2, 0, 0, 0]),
        Err(Error::Service)
    );
    assert_eq!(
        console.linux(&mut mem, 0, [0, plan.entry, 2, 0, 0, 0]),
        Err(Error::Address)
    );
    assert_eq!(
        console.linux(&mut mem, 0, [0, p, 2, 0, 0, 0]),
        Ok(Reply::Value(2))
    );
    assert_eq!(
        console.linux(&mut mem, 0, [0, p + 2, u64::MAX, 0, 0, 0]),
        Ok(Reply::Value(1))
    );
    assert_eq!(mem.read(p, 3).unwrap(), bytes);
    assert_eq!(
        console.linux(&mut mem, 0, [0, p, 2, 0, 0, 0]),
        Ok(Reply::Value(0))
    );
    assert_eq!(console.linux(&mut mem, 3, [0; 6]), Ok(Reply::Value(0)));
    assert_eq!(
        console.linux(&mut mem, 0, [0, p, 2, 0, 0, 0]),
        Err(Error::Service)
    );

    let mut win = Console::default();
    win.stdin = task.stdin;
    let input = win
        .windows(&mut mem, Api::GetStdHandle, [(-10i64) as u64, 0, 0, 0], p)
        .unwrap();
    let Reply::Value(handle) = input else {
        panic!()
    };
    for stream in [1, 2, 99] {
        assert_eq!(
            win.windows(&mut mem, Api::ReadFile, [stream, p + 10, 10, p + 20], p),
            Err(Error::Service)
        );
    }
    let read = [handle, p + 10, 10, p + 20];
    mem.store(p + 40, 8, 1).unwrap();
    assert_eq!(
        win.windows(&mut mem, Api::ReadFile, read, p),
        Err(Error::Service)
    );
    mem.store(p + 40, 8, 0).unwrap();
    assert_eq!(
        win.windows(&mut mem, Api::ReadFile, read, p),
        Ok(Reply::Value(1))
    );
    assert_eq!(mem.number(p + 20, 4).unwrap(), 3);
    assert_eq!(mem.read(p + 10, 3).unwrap(), bytes);
    assert_eq!(
        win.windows(&mut mem, Api::ReadFile, read, p),
        Ok(Reply::Value(1))
    );
    assert_eq!(mem.number(p + 20, 4).unwrap(), 0)
}

#[test]
fn compat_diagnostics_only_report_guest_instruction_or_syscall_number() {
    assert_eq!(
        Error::LinuxService(123).diagnostic(false),
        "System operation unavailable · Linux syscall #123"
    );
    assert!(
        Error::InstructionCode(456)
            .diagnostic(true)
            .ends_with("iced-x86 #456")
    );
    assert_eq!(Error::Limit.diagnostic(true), Error::Limit.describe(true));
}

#[test]
fn reviewed_image_and_input_are_shared_only_as_immutable_bytes_between_runs() {
    let review = Task::new("hello", LINUX.to_vec(), &[])
        .unwrap()
        .with_stdin(b"data".to_vec())
        .unwrap();
    let job = review.with_arguments(&[String::from(" > data")]).unwrap();
    assert!(Arc::ptr_eq(&review.source, &job.source));
    assert!(Arc::ptr_eq(
        review.stdin.as_ref().unwrap(),
        job.stdin.as_ref().unwrap()
    ));
    assert_eq!(job.name(), "hello");
    assert_eq!(job.run().unwrap().stdout, "Hello from Linux > data\n");
    assert!(matches!(
        review.with_arguments(&[String::from("a").repeat(513)]),
        Err(Error::Arguments)
    ));
    let retry = review.with_arguments(&[]).unwrap();
    retry.cancellation().cancel();
    assert_eq!(retry.run(), Err(Error::Cancelled));
    assert_eq!(review.clone().run().unwrap().stdout, "Hello from Linux\n");
    review.cancellation().cancel();
    assert!(matches!(review.with_arguments(&[]), Err(Error::Cancelled)));
}

#[test]
fn document_binding_is_windows_only_and_mutually_exclusive_with_stdin() {
    let task = Task::new("hello.exe", WINDOWS.to_vec(), &[]).unwrap();
    for name in [
        "",
        "../test",
        r"C:\a",
        ".hidden",
        "a/b",
        "txt:stream",
        "*.pc",
        "file.",
        "tail ",
        "NUL",
        "con.txt",
        "Lpt1.pc",
        "COM²",
        "bad\n",
    ] {
        assert!(
            matches!(
                task.clone().with_input(name, Vec::new()),
                Err(Error::Arguments)
            ),
            "{name}"
        );
    }
    assert!(matches!(
        task.clone().with_input("large", alloc::vec![0;MAX_INPUT+1]),
        Err(Error::Limit)
    ));
    let selected = task
        .clone()
        .with_input("文档.pc", b"text".to_vec())
        .unwrap();
    assert!(matches!(
        selected.clone().with_stdin(Vec::new()),
        Err(Error::Arguments)
    ));
    assert!(matches!(
        selected.clone().with_input("other", Vec::new()),
        Err(Error::Arguments)
    ));
    assert!(matches!(
        task.with_stdin(Vec::new())
            .unwrap()
            .with_input("other", Vec::new()),
        Err(Error::Arguments)
    ));
    let second = selected.with_arguments(&["-p".into()]).unwrap();
    assert!(Arc::ptr_eq(
        selected.selected.as_ref().unwrap(),
        second.selected.as_ref().unwrap()
    ));
    assert_eq!(second.argv.len(), 2);
    let linux = Task::new("hello", LINUX.to_vec(), &[]).unwrap();
    assert!(matches!(
        linux.with_input("text", Vec::new()),
        Err(Error::Service)
    ));
}
