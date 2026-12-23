//! User-mode x86-64 runtime for trusted position-independent ELF programs.
//! The runtime translates guest syscalls to Orbita SDK requests, never running
//! binary code on the host, inside the kernel, or in a different OS.
mod bootstrap;
mod debian;
mod download;
pub mod graphics;
mod image;
mod memory;
mod ports;
mod runtime;
mod stack;
mod store;
use orbita_sdk::{
    abi::{self, nr},
    context::{self, Registers, Stop},
};

fn cli(args: &[String]) -> Result<i32, String> {
    let mut args = args;
    let mut trace = false;
    let mut offline = false;
    let mut overlay = store::Store::new();
    let mut exports = Vec::new();
    loop {
        match args {
            [] => {
                println!(
                    "elf list | install NAME [DIR] | build tcc [DIR] | --test | [OPTIONS] PROGRAM [ARGS]"
                );
                println!("Options: --offline --trace --root FILE.tgz --input FILE --export FILE");
                println!("Local compiler tests: elf selftest tcc-built");
                return Ok(0);
            }
            [cmd] if cmd == "--test" => {
                probe()?;
                return Ok(0);
            }
            [cmd] if cmd == "list" => {
                ports::list();
                return Ok(0);
            }
            [cmd, name] if cmd == "selftest" && name == "tcc-built" => {
                let mut tests = store::Store::new();
                bootstrap::mount(&mut tests)?;
                ports::load(&mut tests, "tcc-source")?;
                bootstrap::self_test(&mut tests, trace)?;
                return Ok(0);
            }
            [cmd, ..] if offline && matches!(cmd.as_str(), "install" | "build") => {
                return Err("--offline requires a local program".into());
            }
            [cmd, name, rest @ ..] if cmd == "build" && name == "tcc" && rest.len() <= 1 => {
                bootstrap::build(rest.first().map(std::path::Path::new), trace)?;
                return Ok(0);
            }
            [cmd, profile, rest @ ..] if cmd == "install" && rest.len() <= 1 => {
                ports::install(profile, rest.first().map(std::path::Path::new))?;
                return Ok(0);
            }
            [flag, rest @ ..] if flag == "--trace" => {
                trace = true;
                args = rest
            }
            [flag, rest @ ..] if flag == "--offline" => {
                offline = true;
                args = rest
            }
            [flag, file, rest @ ..] if flag == "--root" => {
                let source = std::fs::File::open(file).map_err(|e| format!("{file}: {e}"))?;
                overlay.archive(std::io::BufReader::with_capacity(65536, source))?;
                args = rest;
            }
            [flag, file, rest @ ..] if flag == "--input" => {
                let name = std::path::Path::new(file)
                    .file_name()
                    .and_then(|v| v.to_str())
                    .ok_or("invalid input filename")?;
                overlay.insert(
                    &format!("/home/{name}"),
                    std::fs::read(file).map_err(|e| format!("{file}: {e}"))?,
                );
                args = rest;
            }
            [flag, file, rest @ ..] if flag == "--export" => {
                let name = std::path::Path::new(file)
                    .file_name()
                    .and_then(|v| v.to_str())
                    .ok_or("invalid output filename")?;
                if std::path::Path::new(file).exists() {
                    return Err(format!("output already exists: {file}"));
                }
                exports.push((format!("/home/{name}"), file));
                args = rest;
            }
            _ => break,
        }
    }
    let mut launch = args.to_vec();
    let program = &args[0];
    if program == "tcc-built" {
        launch[0] = bootstrap::mount(&mut overlay)?;
    } else if let Some(entry) = ports::entry(program) {
        ports::load(&mut overlay, program)?;
        launch[0] = entry.to_string();
    } else if !overlay.files.contains_key(program) && !overlay.links.contains_key(program) {
        let data = std::fs::read(program).map_err(|e| format!("{program}: {e}"))?;
        let key = store::path("/home", program).map_err(|_| "invalid program name")?;
        overlay.insert(&key, data);
        launch[0] = key;
    }
    let code = if offline {
        runtime::run_offline(&mut overlay, &launch, trace)?
    } else {
        runtime::run(&mut overlay, &launch, trace)?
    };
    if code == 0 {
        for (key, path) in exports {
            use std::io::Write;
            let bytes = overlay
                .file(&key)
                .map_err(|_| format!("missing output {key}"))?;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|e| format!("{path}: {e}"))?;
            if let Err(e) = f.write_all(&bytes) {
                drop(f);
                let _ = std::fs::remove_file(path);
                return Err(format!("{path}: {e}"));
            }
        }
    }
    Ok(code)
}

/// Validate real SYSCALL instruction trapping, timer preemption, switching
/// the FS base and retaining vector registers across re-entry.
fn probe() -> Result<(), String> {
    const PROGRAM: &[u8] = &[
        0x64, 0x48, 0x8b, 0x04, 0x25, 0, 0, 0, 0, // mov rax,fs:[0]
        0x66, 0x48, 0x0f, 0x6e, 0xc0, // movq xmm0,rax
        0x0f, 0x05, // syscall
        0xb9, 0x00, 0x00, 0x00, 0x02, // mov ecx,33554432
        0xff, 0xc9, 0x75, 0xfc, // dec ecx / jnz
        0x66, 0x48, 0x0f, 0x7e, 0xc7, // movq rdi,xmm0
        0x0f, 0x05, 0x0f, 0x0b, // syscall / ud2
    ];
    let start = abi::call(nr::HEAP_GROW, 16384, 0, 0, 0);
    if start < context::LOW {
        return Err("anonymous memory unavailable".into());
    }
    let mut r = Registers {
        rip: start,
        rsp: start + 16384,
        fs_base: start + 4096,
        ..Default::default()
    };
    // SAFETY: private, newly allocated and aligned, non-overlapping pages.
    unsafe {
        core::ptr::copy_nonoverlapping(PROGRAM.as_ptr(), start as *mut u8, PROGRAM.len());
        (r.fs_base as *mut u64).write(0x5ac123);
    }
    let mut first = true;
    let mut ticks = 0;
    loop {
        // SAFETY: only our own bounded probe instructions, no arbitrary input.
        match unsafe { context::enter(&mut r) } {
            Some(Stop::Timer) => {
                ticks += 1;
            }
            Some(Stop::Syscall) if first && r.rax == 0x5ac123 => {
                first = false;
                r.rax = 0x8062
            }
            Some(Stop::Syscall) if !first && r.rax == 0x8062 && r.rdi == 0x5ac123 => break,
            _ => {
                return Err(format!(
                    "context stopped at {:#x} ax={:#x} di={:#x}",
                    r.rip, r.rax, r.rdi
                ));
            }
        }
    }
    println!("elf: x86_64 syscall FS SSE OK ticks={ticks}");
    Ok(())
}

/// Run the Orbita command line.
pub fn main() {
    match cli(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(0) => {}
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("elf: {e}");
            std::process::exit(1)
        }
    }
}

/// Run the isolated boot probe from the dedicated test package.
pub fn smoke() -> Result<(), String> {
    probe()?;
    let path = "/pkg/fixture.tgz";
    if !std::path::Path::new(path).exists() {
        println!("elf: probe only");
        return Ok(());
    }
    let mut fs = store::Store::new();
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    fs.archive(std::io::BufReader::with_capacity(65536, file))?;
    let script = fs.file("/test.args").map_err(|_| "missing test.args")?;
    let text = std::str::from_utf8(&script).map_err(|_| "invalid test.args")?;
    let fs_trace = fs.files.contains_key("/debug.trace");
    for line in text.lines().filter(|l| !l.is_empty()) {
        let args = line.split('\t').map(String::from).collect::<Vec<_>>();
        println!("elf: starting {line}");
        let code = if args[0] == "@build-tcc" {
            bootstrap::compile(&mut fs, fs_trace)?;
            0
        } else if args[0] == "@test-tcc" && args.len() == 1 {
            bootstrap::self_test(&mut fs, fs_trace)?;
            0
        } else if args[0] == "@profile" && args.len() == 2 {
            ports::load_fixture(&mut fs, &args[1])?;
            0
        } else if args[0] == "@servo-page" && args.len() == 2 {
            graphics::probe(&fs, &args[1], fs_trace)?;
            0
        } else if args[0] == "@servo-live" && args.len() == 1 {
            graphics::live_probe(&fs, fs_trace)?;
            0
        } else if matches!(args[0].as_str(), "@servo-navigation" | "@servo-https")
            && args.len() == 1
        {
            graphics::navigation_probe(&fs, fs_trace, args[0] == "@servo-https")?;
            0
        } else if args[0] == "@offline" && args.len() > 1 {
            runtime::run_offline(&mut fs, &args[1..], fs_trace)?
        } else if args[0] == "@elf" {
            cli(&args[1..])?
        } else {
            runtime::run(&mut fs, &args, fs_trace)?
        };
        println!("elf: {} exit={code}", args[0]);
        if code != 0 {
            return Err(format!("guest exit {code}"));
        }
    }
    Ok(())
}
