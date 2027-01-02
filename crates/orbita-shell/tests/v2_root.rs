//! Exercise the foreground kernel gate on the host. Compile the real
//! standalone Startup module here so this test needs no extra dependencies.
#![cfg(feature = "runtime")]
extern crate alloc;
extern crate self as orbita_process;

#[path = "../../orbita-kernel/src/hosts/console_startup.rs"]
mod console_startup;
#[path = "../../orbita-kernel/src/abi/foreign/reader_admission.rs"]
mod reader_admission;
#[path = "../../orbita-process/src/startup.rs"]
pub mod startup;
#[path = "../../orbita-kernel/src/abi/foreign/v2_fixed.rs"]
mod v2_fixed;
#[path = "../../orbita-kernel/src/abi/foreign/v2_root.rs"]
mod v2_root;

use alloc::{string::String, vec::Vec};
use orbita_compat::native;
use orbita_shell::{RedirectKind, ShellEnvironment, ShellParser, ShellSystemInfo};
use startup::Startup;
use v2_root::{Layout, select};

fn reader_start() -> Startup {
    let mut start = Startup::new("/sys/source-reader.orbimg", [], [])
        .unwrap()
        .with_identity(1000, 1000);
    start.bounding_capabilities = 0;
    start
}

#[test]
fn only_the_reader_entry_and_compact_stack_are_admitted() {
    let start = reader_start();
    let accepts = |entry, size| reader_admission::eligible(&start, entry, size);
    assert!(accepts(native::BASE, 2 * native::PAGE));
    for entry in [0, native::LOW, native::BASE - 1, native::BASE + 1, u64::MAX] {
        assert!(!accepts(entry, 2 * native::PAGE));
    }
    for size in [0, native::PAGE, 8191, 8193, native::STACK_SIZE, u64::MAX] {
        assert!(!accepts(native::BASE, size));
    }
}

#[test]
fn reader_cannot_borrow_a_launchers_privileges_or_environment() {
    let accepts = |s: &Startup| reader_admission::eligible(s, native::BASE, 2 * native::PAGE);
    for uid in [0, 1, 999, 1000, 5001, u32::MAX - 1, u32::MAX] {
        let mut start = reader_start().with_identity(uid, uid);
        start.bounding_capabilities = 0;
        assert_eq!(accepts(&start), (1000..u32::MAX).contains(&uid));
    }
    let edits: &[fn(&mut Startup)] = &[
        |s| s.pid = 0,
        |s| s.uid = 1001,
        |s| s.real_uid = 1001,
        |s| s.saved_uid = 1001,
        |s| s.gid = 1001,
        |s| s.real_gid = 1001,
        |s| s.saved_gid = 1001,
        |s| s.capabilities = 1,
        |s| s.effective_capabilities = 1,
        |s| s.inheritable_capabilities = 1,
        |s| s.bounding_capabilities = 1,
        |s| s.ambient_capabilities = 1,
        |s| s.environment.extend_from_slice(b"PWD=/\0"),
        |s| s.cwd.extend_from_slice(b"home/user"),
    ];
    for edit in edits {
        let mut start = reader_start();
        edit(&mut start);
        assert!(!accepts(&start));
    }
}

fn ordinary_shell() -> ShellEnvironment {
    let mut env = ShellEnvironment::new(ShellSystemInfo::new("orbita", "gpu", "mem", "screen", 1));
    env.set_cwd("/home/user");
    env
}

fn prepare(env: &ShellEnvironment) -> Startup {
    let script = ShellParser::new()
        .parse_script("./old orbita > answer")
        .unwrap();
    let cmd = &script.pipelines[0].commands[0];
    assert_eq!(cmd.name.as_ref().unwrap().word, "./old");
    assert_eq!(cmd.redirects.len(), 1);
    assert_eq!(cmd.redirects[0].kind, RedirectKind::Output);
    assert_eq!(cmd.redirects[0].target.word, "answer");
    let args: Vec<String> = cmd.args.iter().map(|arg| arg.word.clone()).collect();
    console_startup::prepare(env, "/home/user/old", &args).unwrap()
}

fn image(profile: u32, base: u32, len: u32) -> Vec<u8> {
    let mut bytes = Vec::from(native::image::MAGIC);
    // PIE also needs its complete 56-byte startup table in a loaded extent.
    let count = u32::from(profile == 2);
    for word in [
        profile,
        base + 56,
        1,
        0,
        base * count,
        count,
        base,
        57,
        len,
        5,
    ] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 56]);
    bytes.push(0xc3);
    bytes
}

#[test]
fn shell_command_has_the_same_identity_as_exec_selected() {
    let fixed =
        native::image::read(include_bytes!("../../../assets/test-kit/hello.orbimg")).unwrap();
    let mut env = ordinary_shell();
    for id in [1000, 1371] {
        if id != 1000 {
            env.enter_account("owner", id, true, "owner");
            assert!(env.elevate_account(true));
        }
        env.set_var("UID", "0");
        env.set_var("GID", "0");
        env.set_var("PWD", "/wrong");
        let start = prepare(&env);
        assert_eq!(start.uid, id);
        assert_eq!(start.gid, id);
        assert_eq!(start.bounding_capabilities, 0);
        assert_eq!(start.cwd, b"/home/user");
        assert_eq!(start.arguments, b"/home/user/old\0orbita\0");
        assert_eq!(select(&fixed, &start), Some(Layout::Fixed));
    }
    assert!(console_startup::prepare(&env, "/home/user/old", &["bad\0arg".into()]).is_err());
}

#[test]
fn every_credential_mismatch_stays_out_of_the_direct_root() {
    let blob = image(1, 0x400000, 4096);
    let fixed = native::image::read(&blob).unwrap();
    let start = prepare(&ordinary_shell());
    macro_rules! refused {
        ($($field:ident = $value:expr),+ $(,)?) => {$({
            let mut candidate = start.clone();
            candidate.$field = $value;
            assert!(select(&fixed, &candidate).is_none(), stringify!($field));
            assert_eq!(candidate.$field, $value);
        })+};
    }
    refused!(
        pid = 0,
        uid = 0,
        gid = 0,
        real_uid = 1,
        real_gid = 1,
        saved_uid = 2,
        saved_gid = 2,
        capabilities = 1,
        effective_capabilities = 2,
        inheritable_capabilities = 4,
        bounding_capabilities = u64::MAX,
        ambient_capabilities = 8,
    );
    for id in [0, u32::MAX] {
        assert!(select(&fixed, &start.clone().with_identity(id, id)).is_none());
    }
    let default = Startup::new("old", ["orbita"], [])
        .unwrap()
        .with_identity(1000, 1000);
    assert_eq!(default.bounding_capabilities, u64::MAX);
    assert!(select(&fixed, &default).is_none());
}

#[test]
fn sparse_pie_and_fixed_have_the_same_zero_fill_budget() {
    let start = prepare(&ordinary_shell());
    for (kind, addr, layout) in [(1, 0x400000, Layout::Fixed), (2, 0, Layout::Sparse)] {
        let cap = orbita_compat::MAX_IMAGE as u32;
        let at = image(kind, addr, cap);
        let over = image(kind, addr, cap + 4096);
        assert_eq!(
            select(&native::image::read(&at).unwrap(), &start),
            Some(layout)
        );
        assert_eq!(select(&native::image::read(&over).unwrap(), &start), None);
    }
}

#[test]
fn original_command_and_control_use_the_same_fixed_mapping_policy() {
    // Host-only cross-check using the two inputs from qemu-source-plan.py.
    let raw = include_bytes!("../../orbita-compat/tests/examples/hello.elf");
    let control = include_bytes!("../../../assets/test-kit/hello.orbimg");
    let start = prepare(&ordinary_shell());
    let program = native::Program::parse(raw).unwrap();
    let reference = native::image::read(control).unwrap();
    assert_eq!(select(&program, &start), Some(Layout::Fixed));
    assert_eq!(select(&reference, &start), Some(Layout::Fixed));
    let spans = |p: &native::Program<'_>| {
        p.regions()
            .iter()
            .map(|r| (r.address(), r.length(), r.rights()))
            .collect::<Vec<_>>()
    };
    assert_eq!(spans(&program), spans(&reference));
    assert_eq!(program.entry(), reference.entry());
}

#[test]
fn only_a_complete_single_slot_is_eligible() {
    let start = prepare(&ordinary_shell());
    let raw = include_bytes!("../../orbita-compat/tests/examples/hello.elf");
    let program = native::Program::parse(raw).unwrap();
    assert_eq!(
        v2_fixed::single(select(&program, &start).unwrap(), &program),
        Some(0x400000)
    );
    for (base, len, expected) in [
        (0x200000, 0x200000, Some(0x200000)), // entire first slot
        (0x401000, 0x1ff000, Some(0x400000)), // slot tail including zero-fill
        (0x401000, 0x200000, None),           // zero-fill crosses a PT boundary
        (0x5ff000, 0x2000, None),
        (0x9fff000, 0x1000, Some(0x9e00000)), // last eligible page
    ] {
        let blob = image(1, base, len);
        let p = native::image::read(&blob).unwrap();
        let layout = select(&p, &start).unwrap();
        assert_eq!(v2_fixed::single(layout, &p), expected);
    }
    let pie = image(2, 0, 4096);
    let p = native::image::read(&pie).unwrap();
    assert_eq!(v2_fixed::single(select(&p, &start).unwrap(), &p), None);
    // Even a read-only data segment in a different PT excludes the fast path.
    let mut split = image(1, 0x400000, 4096);
    split[16] = 2;
    split.splice(
        48..48,
        [0x800000u32, 0, 4096, 4]
            .into_iter()
            .flat_map(u32::to_le_bytes),
    );
    let p = native::image::read(&split).unwrap();
    let layout = select(&p, &start).unwrap();
    assert_eq!(v2_fixed::single(layout, &p), None);
}

#[test]
fn win64_console_uses_only_the_separate_sparse_policy() {
    use orbita_compat::Task;
    let shell = prepare(&ordinary_shell());
    for raw in [
        include_bytes!("../../orbita-compat/tests/examples/hello.exe").as_slice(),
        include_bytes!("../../orbita-compat/tests/examples/reader.exe").as_slice(),
    ] {
        let task = Task::new("console.exe", raw.to_vec(), &[]).unwrap();
        let program = task.native_program().unwrap().unwrap();
        let serialized = native::image::import(raw).unwrap();
        let stored = native::image::read(&serialized).unwrap();
        for image in [&program, &stored] {
            assert_eq!(select(image, &shell), None);
            let layout = v2_root::select_windows(image, &shell).unwrap();
            assert_eq!(layout, Layout::Sparse);
            assert_eq!(v2_fixed::single(layout, image), None);
        }
    }
}

#[test]
fn win64_policy_excludes_dialogs_ia32_and_both_linux_layouts() {
    use orbita_compat::Task;
    let start = prepare(&ordinary_shell());
    let refuses = |program: &native::Program<'_>| {
        assert_eq!(v2_root::select_windows(program, &start), None);
    };
    let gui = Task::new(
        "window.exe",
        include_bytes!("../../orbita-compat/tests/examples/window.exe").to_vec(),
        &[],
    )
    .unwrap()
    .with_window()
    .unwrap();
    refuses(&gui.native_window().unwrap().unwrap());
    let short = Task::new(
        "short.exe",
        include_bytes!("../../orbita-compat/tests/examples/hello32.exe").to_vec(),
        &[],
    )
    .unwrap();
    refuses(&short.native_ia32().unwrap().unwrap());
    for (kind, addr) in [(1, 0x400000), (2, 0)] {
        refuses(&native::image::read(&image(kind, addr, 4096)).unwrap());
    }
}

#[test]
fn win64_review_requires_one_unprivileged_owner() {
    let raw = include_bytes!("../../orbita-compat/tests/examples/hello.exe");
    let program = native::Program::parse(raw).unwrap();
    let accepts = |s: &Startup| v2_root::select_windows(&program, s).is_some();
    for uid in [0, 1, 999, 1000, 1001, u32::MAX - 1, u32::MAX] {
        let mut start = Startup::new("test.exe", [], [])
            .unwrap()
            .with_identity(uid, uid);
        assert!(!accepts(&start));
        start.bounding_capabilities = 0;
        assert_eq!(accepts(&start), (1000..u32::MAX).contains(&uid));
    }
    let edits: &[fn(&mut Startup)] = &[
        |s| s.pid = 0,
        |s| s.uid += 1,
        |s| s.real_uid += 1,
        |s| s.saved_uid += 1,
        |s| s.gid += 1,
        |s| s.real_gid += 1,
        |s| s.saved_gid += 1,
        |s| s.capabilities = 1,
        |s| s.effective_capabilities = 2,
        |s| s.inheritable_capabilities = 4,
        |s| s.bounding_capabilities = 8,
        |s| s.ambient_capabilities = 16,
    ];
    for edit in edits {
        let mut start = prepare(&ordinary_shell());
        edit(&mut start);
        assert!(!accepts(&start));
    }
}

#[test]
fn win64_page_budget_includes_the_whole_zero_tail() {
    let start = prepare(&ordinary_shell());
    let cap = orbita_compat::MAX_IMAGE as u32;
    for size in [cap - 4096, cap, cap + 4096] {
        let mut bytes = Vec::from(native::image::MAGIC);
        // One initialized instruction at the end of the allowed PE window.
        let rva = (native::GATES - native::BASE) as u32 - size;
        for word in [3, rva, 1, 1, 0, 0, rva, 1, size, 5] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&[native::WinCall::Exit as u8, 0xc3]);
        let program = native::image::read(&bytes).unwrap();
        assert_eq!(
            program.regions()[0].address() + u64::from(size),
            native::GATES
        );
        assert_eq!(
            v2_root::select_windows(&program, &start).is_some(),
            size <= cap
        );
    }
}
