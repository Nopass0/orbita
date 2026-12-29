//! Cross-check the same constant vectors on a bare AArch64 CPU in QEMU.
//! This optional test has no file/image inputs or devices that write disks.
//! Use the phone guest test to verify real SVC entry and EL0 page rights.
use super::*;
use crate::native::aarch64 as arm;

#[test]
#[ignore = "requires clang, ld.lld, timeout and qemu-system-aarch64"]
fn fixed_vectors_on_aarch64() {
    let mut cases = arithmetic_cases();
    cases.extend(unary_cases());
    cases.extend(comparison_cases());
    cases.extend(float_comparison_cases());
    run(cases);
}

#[test]
#[ignore = "requires clang, ld.lld, timeout and qemu-system-aarch64"]
fn long_vectors_on_aarch64() {
    // A second image keeps ADR distances below one MiB.
    run(long_cases());
}

fn run(cases: Vec<Case>) {
    let dir = env::temp_dir().join(format!(
        "orbita-a64-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    // Image header for QEMU virt. No guest OS or firmware is loaded.
    let mut src = String::from(
        r#"
        .text
        .global _start
    _start:
        b init
        .long 0
        .quad 0x80000, end-_start, 2, 0, 0, 0
        .ascii "ARM\x64"
        .long 0
    init:
        msr daifset,#15
        mov x1,#(3<<20)
        msr cpacr_el1,x1
        isb
        msr fpcr,xzr
        adr x21,results
    "#,
    );
    let mut data = String::new();
    for (i, c) in cases.iter().enumerate() {
        let mut code = Vec::new();
        arm::gate(&mut code, 0);
        arm::gate(&mut code, u32::MAX);
        let sites = arm::method(&mut code, &body(c.ops.clone()).unwrap()).unwrap();
        let entry = sites[0].start;
        for after in sites
            .iter()
            .map(|s| s.resume)
            .chain([arm::TRAP_END, arm::GATE_LEN + arm::TRAP_END])
            .filter(|&v| v != 0)
        {
            let insn = &mut code[after as usize - 4..after as usize];
            assert_eq!(insn, 0xd400_09e1u32.to_le_bytes());
            insn.copy_from_slice(&0xd65f_03c0u32.to_le_bytes()); // RET instead of SVC
        }
        writeln!(
            src,
            "
            adr x0,slots{i}
            mov w8,#128
            mov w9,#-1
            bl image{i}+{entry}
            ldr x2,[x0]
            stp x10,x8,[x21],#16
            str x2,[x21],#8"
        )
        .unwrap();
        writeln!(
            data,
            ".balign 8\nslots{i}: .quad {},{}\n.zero {}\nimage{i}:",
            c.initial[0],
            c.initial[1],
            8 * (MAX_REGISTERS - 2)
        )
        .unwrap();
        for bytes in code.as_chunks::<4>().0 {
            writeln!(data, ".long 0x{:08x}", u32::from_le_bytes(*bytes)).unwrap();
        }
    }
    // Send raw (service, remaining, value) tuples to the PL011, then
    // request poweroff through the board's normal PSCI interface.
    writeln!(
        src,
        r#"
        adr x0,results
        mov x1,#0x09000000
    next:
        ldrb w2,[x0],#1
        str w2,[x1]
        cmp x0,x21
        b.lo next
        movz w0,#8
        movk w0,#0x8400,lsl #16
        hvc #0
        brk #0
        {data}
        .balign 8
    results: .zero {}
    end:
    "#,
        24 * cases.len()
    )
    .unwrap();
    fs::write(dir.join("vectors.s"), src).unwrap();
    let tool = |name, default| env::var(name).unwrap_or_else(|_| String::from(default));
    assert!(
        Command::new(tool("CLANG", "clang"))
            .current_dir(&dir)
            .args([
                "--target=aarch64-none-elf",
                "-c",
                "vectors.s",
                "-o",
                "vectors.o"
            ])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(tool("LD_LLD", "ld.lld"))
            .current_dir(&dir)
            .args([
                "--oformat=binary",
                "-Ttext=0x40080000",
                "-o",
                "vectors.bin",
                "vectors.o"
            ])
            .status()
            .unwrap()
            .success()
    );
    let output = Command::new("timeout")
        .arg("30")
        .arg(tool("QEMU_ARM_BIN", "qemu-system-aarch64"))
        .args([
            "-machine",
            "virt",
            "-cpu",
            "cortex-a72",
            "-m",
            "128M",
            "-nodefaults",
            "-no-reboot",
            "-serial",
            "stdio",
            "-display",
            "none",
            "-net",
            "none",
            "-monitor",
            "none",
            "-kernel",
        ])
        .arg(dir.join("vectors.bin"))
        .output()
        .unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert!(
        output.status.success(),
        "guest stopped with {:?}: {} after {} cases",
        output.status,
        String::from_utf8_lossy(&output.stderr),
        output.stdout.len() / 24
    );
    check_results(&cases, &output.stdout);
    std::println!("ARM64_NATIVE_FIXED_VECTORS_PASS cases={}", cases.len());
}
