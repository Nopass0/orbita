//! Isolated UEFI fixture. Only the reviewed Rust interpreter reads the
//! upstream machine code, and every pass must return the specified bytes.
use orbita_compat::Task;
#[cfg(not(all(target_arch = "x86_64", target_os = "uefi")))]
compile_error!("The CLI sample is for a disposable x86-64 UEFI guest only");

fn ticks() -> u64 {
    // SAFETY: Only this UEFI test harness reads its own x86-64 QEMU clock.
    // The configured CPU provides TSC in firmware. This does not expose
    // the clock instruction or native execution to the interpreted task.
    unsafe { core::arch::x86_64::_rdtsc() }
}

fn check(task: &Task, text: &str) -> u32 {
    let output = task.clone().run().unwrap();
    assert_eq!(output.code, 0);
    assert!(output.stderr.is_empty());
    assert_eq!(output.stdout.as_bytes(), text.as_bytes());
    output.instructions
}

fn exercise(name: &str, task: Task, expected: &str) {
    let steps = check(&task, expected);
    println!("COMPAT_BATCH {name} {steps} 6");
    for round in 1..=9 {
        let start = ticks();
        for _ in 0..6 {
            assert_eq!(check(&task, expected), steps);
        }
        let elapsed = ticks().checked_sub(start).unwrap();
        println!("COMPAT_TICK {name} {round} {elapsed}");
    }
}

fn main() {
    let gunzip = Task::new("gunzip", include_bytes!("gunzip").to_vec(), &["-c".into()])
        .unwrap()
        .with_stdin(include_bytes!("sample.gz").to_vec())
        .unwrap();
    let hex = Task::new(
        "xxd.exe",
        include_bytes!("xxd.exe").to_vec(),
        &["-p".into(), "-u".into(), "-c".into(), "8".into()],
    )
    .unwrap()
    .with_stdin(include_bytes!("sample.bin").to_vec())
    .unwrap();
    let config = Task::new(
        "pkg-config.exe",
        include_bytes!("pkg-config.exe").to_vec(),
        &["--libs".into(), "--cflags".into(), "app.pc".into()],
    )
    .unwrap()
    .with_input("app.pc", include_bytes!("app.pc").to_vec())
    .unwrap();

    exercise("gunzip", gunzip, &"Orbita · Linux\n".repeat(4));
    exercise(
        "xxd",
        hex,
        "0007FF804F726269\n746120C2B7205769\n6E646F777320F09F\nAA900A\n",
    );
    exercise("pkg-config", config, "-DORBITA=1 -lorbitmath -lm\n");
    println!("COMPAT_BENCH_PASS");
    std::process::exit(0);
}
