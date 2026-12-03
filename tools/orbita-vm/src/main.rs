//! Host-side planner, bounded image creator and fixed native KVM smoke test.

use orbita_vm::{CpuBackend, HostHints, VmPlan, disk::DiskImage};
use std::{env, process::ExitCode};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod kvm;

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
mod kvm {
    const UNSUPPORTED: &str = "native KVM checks require Linux on x86-64";

    pub(super) fn probe() -> Result<String, String> {
        Err(UNSUPPORTED.into())
    }

    pub(super) fn smoke() -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }
}

const USAGE: &str = "orbita-vm probe\norbita-vm smoke-kvm\norbita-vm plan <kvm|whp|software> <vcpus> <ram-mib> <disk-mib>\norbita-vm new-disk <new-file-path> <disk-mib>";

/// Runs a single host-side subcommand.
///
/// `args: &[String]` does not include the executable name. Returns `Ok(())`
/// if the requested check or image creation completed; an error contains
/// validation or host I/O details.
///
/// Example: `run(&["probe".into()])` reports visible host capability hints.
fn run(args: &[String]) -> Result<(), String> {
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
            match kvm::probe() {
                Ok(report) => println!("KVM: {report}"),
                Err(error) => println!("KVM unavailable: {error}"),
            }
            Ok(())
        }
        [cmd] if cmd == "smoke-kvm" => {
            kvm::smoke()?;
            println!("KVM smoke passed: guest port output verified and vCPU halted");
            Ok(())
        }
        [cmd, backend, cpus, ram, disk] if cmd == "plan" => {
            let b = match backend.as_str() {
                "kvm" => CpuBackend::Kvm,
                "whp" => CpuBackend::Whp,
                "software" => CpuBackend::Software,
                _ => return Err("backend must be kvm, whp, or software".into()),
            };
            let vm = VmPlan::new(
                b,
                cpus.parse().map_err(|_| "invalid vCPU count")?,
                ram.parse().map_err(|_| "invalid RAM MiB")?,
                disk.parse().map_err(|_| "invalid disk MiB")?,
            )
            .map_err(|e| e.to_string())?;
            println!(
                "validated only: backend={}, vCPUs={}, RAM={} B, disk={} B",
                vm.backend.label(),
                vm.vcpus,
                vm.ram_bytes,
                vm.disk_bytes
            );
            Ok(())
        }
        [cmd, path, disk] if cmd == "new-disk" => {
            let mib: u32 = disk.parse().map_err(|_| "invalid disk MiB")?;
            let image = DiskImage::create_new(path, u64::from(mib) * 1024 * 1024)
                .map_err(|error| format!("could not create disk: {error}"))?;
            println!(
                "created file-backed volume, logical limit {} bytes",
                image.capacity()
            );
            Ok(())
        }
        [cmd] if cmd == "--help" || cmd == "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

/// Reads OS arguments and prints the CLI result. Returns exit code zero on
/// success and nonzero on invalid input or I/O failure.
///
/// Example: `orbita-vm plan kvm 4 512 32`.
fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
