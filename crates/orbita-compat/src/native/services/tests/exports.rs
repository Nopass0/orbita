use super::*;
use crate::native::{Console, Program, ia32, win64};
use crate::platform::Api;
use WinCall::*;

const MODULE: u64 = LOW + PAGE - 3;
const NAME: u64 = LOW + 2 * PAGE;
const DATA: u64 = LOW + 3 * PAGE + 17;
const DYNAMIC: &[WinCall] = &[Exit, LoadA, Resolve, LastError];

fn bind(short: bool, calls: &[WinCall]) -> (Program<'static>, Console) {
    let mut image = if short {
        Program::profile_for(
            include_bytes!("../../../../tests/examples/hello32.exe"),
            false,
            true,
        )
    } else {
        Program::parse(include_bytes!("../../../../tests/examples/hello.exe"))
    }
    .unwrap();
    image.imports = calls.to_vec();
    let stack = image.stack(b"tool.exe\0", b"", 1, 1, None).unwrap();
    let mut process = Console::new(&image, 1, 1, 1);
    process.bind_windows(&stack, None).unwrap();
    assert_eq!(image.imports(), calls);
    (image, process)
}

fn invoke(
    image: &Program<'_>,
    process: &mut Console,
    h: &mut User,
    slot: u64,
    a: u64,
    b: u64,
) -> u64 {
    let mut regs = [a, b, 0, 0];
    let sp = LOW + 64;
    if image.ia32() {
        assert!(h.write(sp + 4, &(a as u32).to_le_bytes()));
        assert!(h.write(sp + 8, &(b as u32).to_le_bytes()));
        regs.fill(u64::MAX);
    }
    let pc = image.gate_return(slot).unwrap();
    let Action::Resume(value) = process.windows(h, slot, pc, sp, regs) else {
        panic!()
    };
    value
}

#[test]
fn module_and_export_names_belong_to_their_own_import_libraries() {
    for (dll, symbol, op) in [
        ("kernel32.DLL", "LoadLibraryA", LoadA),
        ("Kernel32.Dll", "GetProcAddress", Resolve),
        ("AdVaPi32.dll", "SystemFunction036", SystemRandom),
    ] {
        let api = Api::parse(dll.as_bytes(), symbol.as_bytes()).unwrap();
        assert_eq!(WinCall::from_import(api), op);
        assert_eq!(api.name(), symbol);
        assert_eq!(
            Api::parse(b"User32.dll", symbol.as_bytes()),
            Err(Error::Import)
        );
        assert_eq!(
            Api::parse(dll.as_bytes(), symbol.to_ascii_lowercase().as_bytes()),
            Err(Error::Import)
        );
    }
    assert_eq!(
        Api::parse(b"advapi32.dll", b"RtlGenRandom"),
        Err(Error::Import)
    );
    assert_eq!(
        Api::parse(b"kernel32.dll", b"SystemFunction036"),
        Err(Error::Import)
    );
    assert_eq!(
        Api::parse(b"advapi32.dll", b"GetProcAddress"),
        Err(Error::Import)
    );
}

#[test]
fn dynamic_export_is_a_real_gate_at_each_pointer_width_and_resolution_is_local() {
    for short in [false, true] {
        let (image, mut console) = bind(short, DYNAMIC);
        let mut h = User::new();
        h.entropy = Some(0x3d);
        let stride = if short {
            ia32::STRIDE
        } else {
            crate::native::STRIDE
        };
        let gate = image.gate_base() + 4 * stride;
        let code = image.gates();
        assert_eq!(code.len(), 5 * stride as usize);
        let slot = &code[(4 * stride) as usize..];
        if short {
            assert_eq!(&slot[8..12], &4u32.to_le_bytes());
            assert_eq!(&slot[12..17], &[15, 5, 0xc2, 8, 0]);
        } else {
            assert_eq!(&slot[4..8], &4u32.to_le_bytes());
            assert_eq!(&slot[8..11], &[15, 5, 0xc3]);
        }
        assert_eq!(image.gate_return(5), None);
        assert_eq!(console.windows_import(4), Some(SystemRandom));
        assert_eq!(console.windows_import(5), None);
        assert!(h.write(MODULE, b"AdVaPi32.DlL\0"));
        assert!(h.write(NAME, b"SystemFunction036\0"));
        let module = invoke(&image, &mut console, &mut h, 1, MODULE, 0);
        assert_ne!(module, 0);
        assert!(h.write(MODULE, b"advapi32\0"));
        assert_eq!(invoke(&image, &mut console, &mut h, 1, MODULE, 0), module);
        assert_eq!(invoke(&image, &mut console, &mut h, 4, DATA, 16), 0);
        assert_eq!(h.fills, 0);
        assert_eq!(invoke(&image, &mut console, &mut h, 2, module, NAME), gate);
        assert_eq!(invoke(&image, &mut console, &mut h, 2, module, NAME), gate);
        assert_eq!(invoke(&image, &mut console, &mut h, 4, DATA, 16), 1);
        assert_eq!(&h.read(DATA - 1, 18).unwrap()[1..17], &[0x3d; 16]);
        assert_eq!(h.read(DATA - 1, 1).unwrap(), &[0]);
        assert_eq!(h.read(DATA + 16, 1).unwrap(), &[0]);
        assert_eq!(h.fills, 1);
        let (_, mut second) = bind(short, DYNAMIC);
        assert_eq!(invoke(&image, &mut second, &mut h, 2, module, NAME), 0);
        assert_eq!(invoke(&image, &mut second, &mut h, 3, 0, 0), 126);
        assert_eq!(invoke(&image, &mut second, &mut h, 4, DATA, 16), 0);
        assert_eq!(h.fills, 1);
        assert_eq!(
            console.windows(&mut h, 4, gate, LOW, [0; 4]),
            Action::Exit(126)
        );
        assert_eq!(
            console.windows(&mut h, 5, image.gate_return(4).unwrap(), LOW, [0; 4]),
            Action::Exit(126)
        );
    }
}

#[test]
fn other_modules_paths_ordinals_and_non_exact_export_names_are_unavailable() {
    let (image, mut console) = bind(false, DYNAMIC);
    let mut h = User::new();
    for name in [
        b"other.dll\0".as_slice(),
        b"/advapi32\0",
        b".\\advapi32\0",
        b"advapi32.DLLX\0",
        b"\0",
    ] {
        assert!(h.write(MODULE, name));
        assert_eq!(invoke(&image, &mut console, &mut h, 1, MODULE, 0), 0);
        assert_eq!(invoke(&image, &mut console, &mut h, 3, 0, 0), 126);
    }
    assert!(h.write(MODULE, b"advapi32\0"));
    let module = invoke(&image, &mut console, &mut h, 1, MODULE, 0);
    assert_ne!(module, 0);
    for name in [
        b"systemfunction036\0".as_slice(),
        b"SystemFunction036X\0",
        b"RtlGenRandom\0",
        b"SystemFunction035\0",
    ] {
        assert!(h.write(NAME, name));
        assert_eq!(invoke(&image, &mut console, &mut h, 2, module, NAME), 0);
        assert_eq!(invoke(&image, &mut console, &mut h, 3, 0, 0), 127);
    }
    assert!(h.write(NAME, b"SystemFunction036\0"));
    for ordinal in [0, 36, 65535] {
        assert_eq!(invoke(&image, &mut console, &mut h, 2, module, ordinal), 0);
        assert_eq!(invoke(&image, &mut console, &mut h, 3, 0, 0), 127);
    }
    assert_eq!(invoke(&image, &mut console, &mut h, 2, module + 1, NAME), 0);
    assert_eq!(invoke(&image, &mut console, &mut h, 3, 0, 0), 126);
    assert_eq!(invoke(&image, &mut console, &mut h, 4, DATA, 16), 0);
    assert_eq!(h.fills, 0);
}

#[test]
fn system_random_does_not_expose_a_failed_fill_change_read_only_bytes_or_use_host_time() {
    let (image, mut console) = bind(false, &[Exit, SystemRandom, Resolve, LoadA]);
    let mut h = User::new();
    h.now = 10;
    h.utc = Some(1_000_000);
    assert_eq!(image.gate_return(4), None);
    assert_eq!(image.gates().len(), 64);
    assert!(h.write(NAME, b"SystemFunction036\0"));
    assert!(h.write(MODULE, b"advapi32\0"));
    let module = invoke(&image, &mut console, &mut h, 3, MODULE, 0);
    assert_eq!(
        invoke(&image, &mut console, &mut h, 2, module, NAME),
        image.gate_base() + 16
    );
    h.data.fill(0x81);
    for size in [1, 16, 256, 257, crate::MAX_INPUT as u64] {
        assert_eq!(invoke(&image, &mut console, &mut h, 1, LOW, size), 0);
        assert!(h.data.iter().all(|&b| b == 0x81));
    }
    assert_eq!(h.fills, 5);
    h.entropy = Some(0x33);
    for (ptr, size) in [
        (0, 16),
        (LOW, 0),
        (LOW, crate::MAX_INPUT as u64 + 1),
        (LOW + 4 * PAGE - 15, 16),
        (LOW, u32::MAX as u64),
    ] {
        assert_eq!(invoke(&image, &mut console, &mut h, 1, ptr, size), 0);
        assert!(h.data.iter().all(|&b| b == 0x81));
    }
    assert_eq!(h.fills, 5);
    h.read_only = true;
    assert_eq!(invoke(&image, &mut console, &mut h, 1, LOW, 16), 0);
    assert!(h.data.iter().all(|&b| b == 0x81));
    h.read_only = false;
    assert_eq!(
        invoke(&image, &mut console, &mut h, 1, LOW, (1 << 32) | 16),
        1
    );
    assert_eq!(&h.data[..16], &[0x33; 16]);
    assert_eq!(h.data[16], 0x81);
    assert_eq!(
        invoke(
            &image,
            &mut console,
            &mut h,
            1,
            LOW,
            crate::MAX_INPUT as u64
        ),
        1
    );
    assert!(h.data.iter().all(|&b| b == 0x33));
}

#[test]
fn a_dynamic_gate_never_displaces_a_callback_a_full_table_or_a_static_import() {
    assert_eq!(win64::random_slot(&[LoadA, Exit], false), None);
    assert_eq!(win64::random_slot(&[Resolve, Exit], false), None);
    assert_eq!(win64::random_slot(&[LoadA, Resolve, Modal], false), None);
    for (short, stride) in [(true, ia32::STRIDE), (false, crate::native::STRIDE)] {
        let capacity = (PAGE / stride) as usize;
        let mut calls = vec![Exit; capacity];
        calls[0] = LoadA;
        calls[1] = Resolve;
        assert_eq!(win64::random_slot(&calls, short), None);
        assert_eq!(
            win64::random_slot(&calls[..capacity - 1], short),
            Some(capacity - 1)
        );
        calls[capacity - 1] = SystemRandom;
        assert_eq!(win64::random_slot(&calls, short), Some(capacity - 1));
    }
}
