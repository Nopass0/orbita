//! Host planner, bounded image, and explicit QEMU reference launcher.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod kvm_probe;
mod reference;

use orbita_vm::{CpuBackend, HostHints, VmPlan, disk::DiskImage};
use std::{env, ffi::OsString, path::Path, process::ExitCode};

const USAGE: &str = "orbita-vm probe [kvm]\norbita-vm plan <kvm|whp|software> <vcpus> <ram-mib> <disk-mib>\norbita-vm new-disk <new-file-path> <disk-mib>\norbita-vm <run|build-run> qemu <vcpus> <ram-mib> <disk-mib> [--smoke]";

/// Runs a host-side subcommand from native arguments, excluding the executable.
///
/// `args: Vec<OsString>` contains native command words and paths. The
/// `new-disk` path is passed to the filesystem without conversion. The size
/// and other command arguments must be text. Returns `Ok(())` on success or a
/// diagnostic; does not unwind on arguments that are not Unicode.
/// Example: `run(vec!["probe".into()])` reports hints without starting a guest.
fn run(args: Vec<OsString>) -> Result<(), String> {
    if let [cmd, path, disk] = args.as_slice()
        && cmd == "new-disk"
    {
        let mib: u32 = disk
            .to_str()
            .and_then(|s| s.parse().ok())
            .ok_or("invalid disk MiB")?;
        let image = DiskImage::create_new(Path::new(path), u64::from(mib) * 1024 * 1024)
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

/// Runs a subcommand whose arguments are required to be Unicode text.
///
/// `args: &[String]` does not include the executable name. Returns `Ok(())`
/// if the requested check or reference launch completed; an error contains
/// validation or host I/O details. Only run and build-run start a guest.
///
/// Example: `run_text(&["probe".into()])` reports visible host capability hints.
fn run_text(args: &[String]) -> Result<(), String> {
    match args {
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
                "Reference QEMU/TCG is explicit; native VMM, Vulkan presentation and PCI passthrough are unavailable."
            );
            Ok(())
        }
        [cmd, backend] if cmd == "probe" && backend == "kvm" => probe_kvm(),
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
                return Err("only explicit reference backend qemu can boot; native KVM/WHP are not implemented".into());
            }
            let smoke = match rest {
                [] => false,
                [flag] if flag == "--smoke" => true,
                _ => return Err(USAGE.into()),
            };
            let plan = parse_plan(CpuBackend::Software, cpus, ram, disk)?;
            reference::launch(plan, cmd == "build-run", smoke)
        }
        [cmd] if cmd == "--help" || cmd == "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

/// Explicitly query Linux x86-64 KVM, distinct from the default hint scan.
fn probe_kvm() -> Result<(), String> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        kvm_probe::run()
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        Err("KVM probe is available only on Linux x86-64".into())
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
