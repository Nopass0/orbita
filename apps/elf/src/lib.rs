//! User-mode x86-64 runtime for trusted position-independent ELF programs.
//! The runtime translates guest syscalls to Orbita SDK requests, never running
//! binary code on the host, inside the kernel, or in a different OS.
use orbita_linux_abi::{runtime, store};
#[cfg(test)]
use orbita_linux_abi::{image, memory};
mod bootstrap;
mod debian;
mod download;
pub mod graphics;
mod node_build;
mod ports;
mod project;
mod sdk_build;
mod upstream;
#[cfg(any(feature = "v8-worker", test))]
pub use runtime::v8::serve as serve_v8;
use orbita_sdk::{
    abi::{self, nr},
    context::{self, Registers, Stop},
};

fn cli(args: &[String]) -> Result<i32, String> {
    let original = args;
    let mut args = args;
    let mut trace = false;
    let mut stats = false;
    let mut offline = false;
    let mut window = false;
    let mut overlay = store::Store::new();
    let mut exports = Vec::new();
    let mut import = project::Import::default();
    let mut profiles = Vec::new();
    loop {
        match args {
            [] => {
                println!(
                    "elf list | install NAME [DIR] | build tcc [DIR] | --test | [OPTIONS] PROGRAM [ARGS]"
                );
                println!("Options: --window [--stats] --offline --trace --root FILE.tgz --with PROFILE --project DIR");
                println!("Offline display from /pkg/telegram.tgz: bg elf --bundle telegram");
                println!("GDBus notification test: bg elf notify or bg elf --bundle gdbus");
                println!("Inputs: --input FILE --input-as FILE RELATIVE_PATH");
                println!("Outputs: --export FILE --export-from RELATIVE_PATH FILE");
                println!("elf [--offline] build node [--configure | --base] [DIR]");
                println!("elf [--offline] build PROJECT COMPONENT [DIR]");
                println!("Components: zed snippet, bun test_schedule, servo xpath");
                println!("elf [--offline] native [--full] FILE.c|cc|cpp|cxx|rs -o NAME.orbexec");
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
            [cmd, rest @ ..] if cmd == "native" => {
                if !original[..original.len() - args.len()].iter()
                    .all(|arg| matches!(arg.as_str(), "--trace" | "--offline")) {
                    return Err("native: use a single source file without an overlay".into());
                }
                sdk_build::build(rest, trace, offline)?;
                return Ok(0);
            }
            [cmd, name] if cmd == "selftest" && name == "tcc-built" => {
                let mut tests = store::Store::new();
                bootstrap::mount(&mut tests)?;
                ports::load(&mut tests, "tcc-source")?;
                bootstrap::self_test(&mut tests, trace)?;
                return Ok(0);
            }
            [cmd, name, rest @ ..]
                if cmd == "build" && matches!(name.as_str(), "zed" | "bun" | "servo") =>
            {
                let (part, dir) = match rest {
                    [part] => (part.as_str(), None),
                    [part, path] if !path.starts_with('-') => (part.as_str(), Some(std::path::Path::new(path))),
                    _ => return Err("select a component: zed snippet, bun test_schedule, servo xpath".into()),
                };
                upstream::Component::select(name, part)?.build(upstream::Options { mirror: dir, trace, offline })?;
                return Ok(0);
            }
            [cmd, name, rest @ ..] if cmd == "build" && name == "node" => {
                node_build::build(rest, trace, offline)?;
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
            [name] if name == "notify" && args.len() == original.len() => {
                let mut root = store::Store::new();
                ports::load(&mut root, "gdbus")?;
                return runtime::notification_demo::show(&mut root);
            }
            [flag, client] if flag == "--bundle" && client == "gdbus" && args.len() == original.len() => {
                let mut root = ports::bundled("gdbus")?;
                return runtime::notification_demo::show(&mut root);
            }
            [flag, client] if flag == "--bundle" && client == "telegram" => {
                if !original[..original.len() - args.len()].iter()
                    .all(|arg| matches!(arg.as_str(), "--trace" | "--offline" | "--window" | "--stats"))
                {
                    return Err("bundled client requires an isolated profile".into());
                }
                let mut root = ports::bundled("telegram")?;
                return runtime::wayland::window(
                    &mut root, &["/Telegram/Telegram".into()], trace, true, stats, ports::icons::profile(client), true);
            }
            [flag, rest @ ..] if flag == "--window" => {
                window = true;
                args = rest
            }
            [flag, rest @ ..] if flag == "--stats" => {
                stats = true;
                args = rest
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
                import.file(&mut overlay, std::path::Path::new(file), &project::basename(file)?)?;
                args = rest;
            }
            [flag, file, relative, rest @ ..] if flag == "--input-as" => {
                import.file(&mut overlay, std::path::Path::new(file), &project::key(relative)?)?;
                args = rest;
            }
            [flag, root, rest @ ..] if flag == "--project" => {
                import.directory(&mut overlay, root)?;
                args = rest;
            }
            [flag, name, rest @ ..] if flag == "--with" => {
                if !ports::source(name) && ports::entry(name).is_none() {
                    return Err(format!("unknown tool profile: {name}"));
                }
                if !profiles.contains(&name.as_str()) { profiles.push(name.as_str()); }
                args = rest;
            }
            [flag, relative, file, rest @ ..] if flag == "--export-from" => {
                exports.push((project::key(relative)?, file));
                args = rest;
            }
            [flag, file, rest @ ..] if flag == "--export" => {
                exports.push((project::basename(file)?, file));
                args = rest;
            }
            [flag, ..] if flag.starts_with("--") => {
                return Err(format!("missing argument or unknown option: {flag}"));
            }
            _ => break,
        }
    }
    let mut launch = args.to_vec();
    let program = &args[0];
    for (i, (_, file)) in exports.iter().enumerate() {
        if std::path::Path::new(file).exists() || exports[..i].iter().any(|(_, prev)| prev == file) {
            return Err(format!("output already exists or requested twice: {file}"));
        }
    }
    if ports::entry(program).is_some() && !profiles.contains(&program.as_str()) {
        profiles.push(program);
    }
    ports::load_profiles(&mut overlay, &profiles, false)?;
    if program == "tcc-built" {
        launch[0] = bootstrap::mount(&mut overlay)?;
    } else if program == "node-built" {
        launch[0] = node_build::mount(&mut overlay)?;
    } else if let Some(entry) = ports::entry(program) {
        launch[0] = entry.to_string();
    } else {
        let key = store::path("/home", program).map_err(|_| "invalid program name")?;
        if overlay.command(&key).is_none() && overlay.file(&key).is_err() {
            let data = std::fs::read(program).map_err(|e| format!("{program}: {e}"))?;
            overlay.insert(&key, data);
        }
        launch[0] = key;
    }
    let graphical = launch[0] == "/Telegram/Telegram" && !launch.iter().any(|v| v == "-quit");
    let code = if window || graphical {
        let app = if profiles.len() == 1 && !original.iter().any(|arg| arg == "--root") {
            ports::icons::profile(program)
        } else {
            None
        };
        runtime::wayland::window(&mut overlay, &launch, trace, offline, stats, app, false)?
    } else if stats {
        return Err("--stats requires a Wayland window".into());
    } else if offline {
        runtime::run_offline(&mut overlay, &launch, trace)?
    } else {
        runtime::run(&mut overlay, &launch, trace)?
    };
    if code == 0 {
        for (key, path) in exports {
            project::export(&overlay, &key, path)?;
        }
    }
    Ok(code)
}

#[cfg(test)]
#[test]
fn cli_dispatches_orbita_shell_inside_the_overlay_without_an_executable_file() {
    let line = ["--offline", "/bin/sh", "-ec", "mkdir -p tmp && cd tmp && touch a && test -f a"];
    assert_eq!(cli(&line.map(String::from)), Ok(0));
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
        } else if matches!(args[0].as_str(), "@node-base" | "@node-build") && args.len() == 1 {
            let goal = if args[0] == "@node-base" {
                node_build::Goal::Base
            } else {
                node_build::Goal::Node
            };
            node_build::compile(&mut fs, goal, fs_trace)?;
            0
        } else if args[0] == "@sdk-native" && args.len() == 1 {
            sdk_build::probe(&mut fs, fs_trace)?;
            0
        } else if args[0] == "@component" && args.len() == 3 {
            upstream::Component::select(&args[1], &args[2])?.compile(&mut fs, fs_trace)?;
            0
        } else if args[0] == "@test-tcc" && args.len() == 1 {
            bootstrap::self_test(&mut fs, fs_trace)?;
            0
        } else if args[0] == "@profile" && args.len() > 1 {
            let profiles: Vec<_> = args[1..].iter().map(String::as_str).collect();
            ports::load_profiles(&mut fs, &profiles, true)?;
            0
        } else if args[0] == "@servo-page" && args.len() == 2 {
            graphics::probe(&fs, &args[1], fs_trace)?;
            0
        } else if args[0] == "@servo-media" && args.len() == 1 {
            graphics::media_probe(&fs, fs_trace)?;
            0
        } else if args[0] == "@servo-live" && args.len() == 1 {
            graphics::live_probe(&fs, fs_trace)?;
            0
        } else if matches!(args[0].as_str(), "@servo-navigation" | "@servo-https")
            && args.len() == 1
        {
            graphics::navigation_probe(&fs, fs_trace, args[0] == "@servo-https")?;
            0
        } else if args[0].starts_with("@chromium-") || args[0].starts_with("@chrome-") {
            graphics::chromium_probe(&mut fs, &args, fs_trace)?;
            0
        } else if args[0] == "@telegram-frame" && args.len() == 1 {
            graphics::telegram::run(&mut fs, fs_trace)?;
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
