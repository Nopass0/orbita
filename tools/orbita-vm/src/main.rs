//! Orbita VM direct boot, host planner, disk tools and QEMU reference profiles.

// The winit / Vulkan event endpoint crosses the guest thread boundary.
#![cfg_attr(feature = "window", recursion_limit = "256")]

mod audio;
mod camera;
mod endpoint;
mod sensors;
mod devices;
mod reference;
mod pair;
#[cfg(feature = "machine")]
mod machine;
#[cfg(feature = "machine")]
mod scanout;

use orbita_vm::{CpuBackend, HostHints, VmPlan, disk::DiskImage};
use std::{env, ffi::OsString, path::Path, process::ExitCode};

const USAGE: &str = "orbita-vm boot <kernel.efi> <disk.img> [--terminal | --window [--phone]] [--accel=auto|software|kvm|whp] [--network [--host-loopback]] [--frame new.ppm] [--require-gpu] [--cpu-ui] (feature machine)\norbita-vm probe\norbita-vm pair <init|show|run|status|event|scenario|usb|connect|disconnect|qmp|stats|start|stop> <dir> [...]\norbita-vm build-handset\norbita-vm <run|build-run> qemu <1..4> <384..1024> <1..256> --phone-arm64 [--network] [--audio[=driver]] [--sensors[=portrait|left|right|desk|night]] [--camera[=file.mjpg]] [--smoke] [radio flags]\norbita-vm plan <kvm|whp|software> <vcpus> <ram-mib> <disk-mib>\norbita-vm new-orbitafs <new-file-path> <disk-mib>\norbita-vm new-disk <new-file-path> <disk-mib>\norbita-vm <run|build-run> qemu <vcpus> <ram-mib> <disk-mib> [--phone|--virgl|--vulkan|--displays=1..4] [--accel=auto|kvm|whpx|tcg] [--resolution=1280x720] [--network] [--audio[=driver]] [--smoke] [--battery=none|0..100[+]] [--sim=off|none|pin|search|denied|2g|3g|4g|5g|roaming] [--signal=0..31|99] [--ring=NUMBER] [--devices] [--usb-debug] [--camera[=file.mjpg]] [--sensors[=portrait|left|right|desk|night]]";

/// Runs a host-side subcommand from native arguments, excluding the executable.
///
/// `args: Vec<OsString>` contains native command words and paths. The
/// `new-disk` path is passed to the filesystem without conversion. The size
/// and other command arguments must be text. Returns `Ok(())` on success or a
/// diagnostic; does not unwind on arguments that are not Unicode.
/// Example: `run(vec!["probe".into()])` reports hints without starting a guest.
fn run(args: Vec<OsString>) -> Result<(), String> {
    if let [cmd, kernel, disk, rest @ ..] = args.as_slice()
        && cmd == "boot"
    {
        #[cfg(feature = "machine")]
        {
            let options=machine::Options::parse(rest)?;
            return machine::boot(Path::new(kernel),Path::new(disk),options).map_err(|e|format!("Orbita VM: {e}"));
        }
        #[cfg(not(feature = "machine"))]
        {
            let _=(kernel,disk,rest);
            return Err("direct boot needs --features machine, use dm alias runvm".into());
        }
    }
    if let [cmd, rest @ ..] = args.as_slice()
        && cmd == "pair"
    {
        return pair::run(rest);
    }
    if let [cmd, path, disk] = args.as_slice()
        && (cmd == "new-disk" || cmd == "new-orbitafs")
    {
        let mib: u32 = disk
            .to_str()
            .and_then(|s| s.parse().ok())
            .ok_or("invalid disk MiB")?;
        let bytes = u64::from(mib) * 1024 * 1024;
        let image = if cmd == "new-orbitafs" {
            DiskImage::create_orbitafs(Path::new(path), bytes)
        } else {
            DiskImage::create_new(Path::new(path), bytes)
        }
            .map_err(|error| format!("could not create disk: {error}"))?;
        println!(
            "created file-backed volume, logical limit {} bytes",
            image.capacity()
        );
        return Ok(());
    }

    let text = args
        .into_iter()
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "expected text for command, profile and flags")
        })
        .collect::<Result<Vec<_>, _>>()?;
    run_text(&text)
}

/// Accept independent switches in any order, at most once.
fn launch_flags(args: &[String]) -> Result<(reference::Guest, bool, bool), String> {
    let mut guest = reference::Guest::Desktop;
    let mut smoke = false;
    let mut network = false;
    for arg in args {
        match arg.as_str() {
            "--phone" if guest == reference::Guest::Desktop => guest = reference::Guest::Phone,
            "--virgl" if guest == reference::Guest::Desktop => guest = reference::Guest::Virgl,
            "--vulkan" if guest == reference::Guest::Desktop => guest = reference::Guest::Vulkan,
            "--displays=1" | "--displays=2" | "--displays=3" | "--displays=4"
                if guest == reference::Guest::Desktop => {
                    let count = arg.as_bytes()[arg.len() - 1] - b'0';
                    guest = reference::Guest::Displays(count);
                }
            "--smoke" if !smoke => smoke = true,
            "--network" if !network => network = true,
            _ => return Err(USAGE.into()),
        }
    }
    Ok((guest, smoke, network))
}

/// Runs a subcommand whose arguments are required to be Unicode text.
///
/// `args: &[String]` does not include the executable name. Returns `Ok(())`
/// if the requested check or reference launch completed; an error contains
/// validation or host I/O details. Only run and build-run start a guest.
///
/// Example: `run_text(&["probe".into()])` reports visible host capability hints.
fn run_text(args: &[String]) -> Result<(), String> {
    match args {
        [cmd] if cmd == "build-handset" => reference::arm::build(),
        [cmd] if cmd == "probe" => {
            let h = HostHints::inspect();
            println!(
                "host={} {}; logical threads={:?}",
                h.os, h.architecture, h.logical_threads
            );
            println!(
                "Linux device hints: KVM={}, DRM render={}, VFIO={}",
                h.kvm_node_visible, h.drm_render_node_visible, h.vfio_node_visible
            );
            println!(
                "Reference QEMU/TCG supports --displays=1..4 (VirtIO), --virgl and --vulkan (Venus). Native KVM/WHP and PCI passthrough are unavailable."
            );
            Ok(())
        }
        [cmd, backend, cpus, ram, disk] if cmd == "plan" => {
            let b = match backend.as_str() {
                "kvm" => CpuBackend::Kvm,
                "whp" => CpuBackend::Whp,
                "software" => CpuBackend::Software,
                _ => return Err("backend must be kvm, whp, or software".into()),
            };
            let vm = parse_plan(b, cpus, ram, disk)?;
            println!(
                "validated only: backend={}, vCPUs={}, RAM={} B, disk={} B",
                vm.backend.label(),
                vm.vcpus,
                vm.ram_bytes,
                vm.disk_bytes
            );
            Ok(())
        }
        [cmd, backend, cpus, ram, disk, rest @ ..] if cmd == "run" || cmd == "build-run" => {
            if backend != "qemu" {
                return Err("only explicit reference backend qemu is supported by run. Use boot for native Orbita VM".into());
            }
            if rest.iter().any(|f| f == "--phone-arm64") {
                let plan = parse_plan(CpuBackend::Software, cpus, ram, disk)?;
                return reference::arm::launch(plan, cmd == "build-run", rest);
            }
            let (audio, rest) = audio::Output::extract(rest)?;
            let (camera, rest) = camera::Choice::extract(&rest)?;
            let (profile, flags) = devices::Profile::parse(&rest, rest.iter().any(|f|f == "--phone"))?;
            let (tuning, flags) = reference::tuning::Tuning::extract(&flags)?;
            let (guest, smoke, network) = launch_flags(&flags)?;
            let plan = parse_plan(CpuBackend::Software, cpus, ram, disk)?;
            reference::launch(tuning, plan, cmd == "build-run", guest, smoke, network, profile, camera, audio)
        }
        [cmd, rest @ ..] if cmd == "modem" => {
            let (profile, other) = devices::Profile::parse(rest, true)?;
            if !other.is_empty() || profile.usb_debug || profile.sensors.is_some() || rest.iter().any(|arg|arg=="--devices") {
                return Err("modem accepts only device configuration flags".into());
            }
            devices::run(profile, std::io::stdin().lock(), std::io::stdout(), None).map_err(|e|e.to_string())
        }
        [cmd] if cmd == "--help" || cmd == "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

/// Checks the textual resource values before any build, copy or guest launch.
fn parse_plan(backend: CpuBackend, cpus: &str, ram: &str, disk: &str) -> Result<VmPlan, String> {
    VmPlan::new(
        backend,
        cpus.parse().map_err(|_| "invalid vCPU count")?,
        ram.parse().map_err(|_| "invalid RAM MiB")?,
        disk.parse().map_err(|_| "invalid disk MiB")?,
    )
    .map_err(|error| error.to_string())
}

/// Reads OS arguments and prints the CLI result. Returns exit code zero on
/// success and nonzero on invalid input or I/O failure.
///
/// Example: `orbita-vm plan kvm 4 512 32`.
fn main() -> ExitCode {
    match run(env::args_os().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{launch_flags, reference::Guest};

    #[test]
    fn manager_keeps_direct_boot_separate_from_the_qemu_reference() {
        let source = include_str!("../../../dm.yaml");
        let lf = source.replace("\r\n", "\n");
        for text in [&lf, &lf.replace('\n', "\r\n")] {
            check_vm_aliases(text);
        }
    }

    fn check_vm_aliases(source: &str) {
        // str::lines handles both Windows and Unix checkouts, including a
        // final line without a terminator. Stop at the next YAML section.
        let mut lines = source.lines();
        assert!(lines.any(|line| line == "aliases:"), "missing aliases in dm.yaml");
        let section = lines.take_while(|line| {
            line.is_empty() || line.starts_with(' ') || line.starts_with('#')
        });
        let cmd = |name: &str| {
            let prefix = format!("  {name}: ");
            let mut aliases = section.clone().filter_map(|line| line.strip_prefix(&prefix));
            let value = aliases.next().unwrap_or_else(|| panic!("missing alias {name}"));
            assert!(aliases.next().is_none(), "duplicate alias {name}");
            value.trim_matches('"')
        };
        let terminal = cmd("runvm");
        assert!(terminal.starts_with("cargo kernel --locked && cargo run --locked --release -p orbita-vm"));
        assert!(terminal.contains("-- boot target/x86_64-orbita-uefi/release/orbita-kernel.efi target/orbita-vm-5g.img --terminal"));
        for name in ["vm", "vm-phone", "runvm"] {
            let launch = cmd(name);
            assert!(launch.contains(" --network"));
            assert!(!launch.contains("--host-loopback") && !launch.contains("qemu"));
        }
        assert!(cmd("vm-run").contains("build-run qemu"));
    }

    #[test]
    fn virtual_screens_are_bounded_exclusive_and_reusable_with_network() {
        for n in 1..=4 {
            let flag = format!("--displays={n}");
            assert_eq!(launch_flags(&[flag.clone(), "--smoke".into(), "--network".into()]),
                Ok((Guest::Displays(n), true, true)));
            for other in ["--displays=1", "--phone", "--virgl", "--vulkan"] {
                assert!(launch_flags(&[flag.clone(),other.into()]).is_err());
                assert!(launch_flags(&[other.into(),flag.clone()]).is_err());
            }
        }
        for bad in ["", "-1", "0", "5", "03", "3,addr=0", "999"] {
            assert!(launch_flags(&[format!("--displays={bad}")]).is_err());
        }
    }

    #[test]
    fn graphics_profiles_are_explicit_and_exclusive() {
        for (flag, kind) in [("--virgl", Guest::Virgl), ("--vulkan", Guest::Vulkan)] {
            assert_eq!(
                launch_flags(&["--network".into(), flag.into(), "--smoke".into()]),
                Ok((kind, true, true))
            );
            for other in ["--virgl", "--vulkan", "--phone"] {
                assert!(launch_flags(&[flag.into(), other.into()]).is_err());
                assert!(launch_flags(&[other.into(), flag.into()]).is_err());
            }
        }
    }

    #[test]
    fn phone_and_smoke_are_orthogonal_and_duplicates_are_errors() {
        assert_eq!(launch_flags(&[]), Ok((Guest::Desktop, false, false)));
        assert_eq!(launch_flags(&["--smoke".into()]), Ok((Guest::Desktop, true, false)));
        assert_eq!(launch_flags(&["--phone".into()]), Ok((Guest::Phone, false, false)));
        assert_eq!(
            launch_flags(&["--network".into(), "--phone".into(), "--smoke".into()]),
            Ok((Guest::Phone, true, true))
        );
        assert!(launch_flags(&["--network".into(), "--network".into()]).is_err());
        for (a, b) in [("--phone", "--smoke"), ("--smoke", "--phone")] {
            assert_eq!(launch_flags(&[a.into(), b.into()]), Ok((Guest::Phone, true, false)));
            assert!(launch_flags(&[a.into(), a.into()]).is_err());
        }
    }
}
