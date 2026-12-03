//! Host-side groundwork for Orbita VM. This crate does not boot a guest yet.
//! The validated resource plan and bounded sparse image do not grant a guest
//! access to host devices, physical memory or a raw disk.

pub mod disk;

use std::{error::Error, fmt, path::Path, thread};

/// Minimum guest memory in mebibytes, for the initial x86-64 plan.
pub const MIN_RAM_MIB: u32 = 256;
/// Maximum guest memory in mebibytes accepted by the initial planner.
pub const MAX_RAM_MIB: u32 = 16_384;
/// Maximum number of virtual processors accepted by the initial planner.
pub const MAX_VCPUS: u16 = 64;
const MIB: u64 = 1024 * 1024;

/// Requested host virtualization family; none are wired to a boot path yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuBackend {
    /// Linux Kernel-based Virtual Machine (x86-64 milestone).
    Kvm,
    /// Windows Hypervisor Platform (x86-64 milestone).
    Whp,
    /// No hardware acceleration; intended for development/reference.
    Software,
}

impl CpuBackend {
    /// Returns the stable lowercase CLI label for this backend.
    ///
    /// This method performs no capability probing.
    ///
    /// ```
    /// assert_eq!(orbita_vm::CpuBackend::Kvm.label(), "kvm");
    /// ```
    pub const fn label(self) -> &'static str {
        match self {
            Self::Kvm => "kvm",
            Self::Whp => "whp",
            Self::Software => "software",
        }
    }
}

/// A supported, syntactically valid resource plan, not a running VM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VmPlan {
    /// Requested host backend.
    pub backend: CpuBackend,
    /// Guest-visible virtual processor count.
    pub vcpus: u16,
    /// Requested guest memory in bytes, not a host physical address.
    pub ram_bytes: u64,
    /// Maximum logical size of the virtual volume in bytes.
    pub disk_bytes: u64,
}

/// An unsupported value in the requested resource plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanError {
    /// vCPU count was zero or exceeded the planner limit.
    Vcpus,
    /// Guest RAM was outside the planner limits.
    Ram,
    /// Virtual volume exceeds the disk policy or is zero.
    Disk,
}

impl fmt::Display for PlanError {
    /// Formats the validation failure into `f: &mut fmt::Formatter<'_>`;
    /// returns the formatter's `fmt::Result`.
    ///
    /// ```
    /// assert!(orbita_vm::PlanError::Vcpus.to_string().contains("vCPU"));
    /// ```
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vcpus => write!(f, "vCPU count must be in 1..={MAX_VCPUS}"),
            Self::Ram => write!(
                f,
                "guest memory must be in {MIN_RAM_MIB}..={MAX_RAM_MIB} MiB"
            ),
            Self::Disk => write!(f, "virtual disk must be in 1..=65536 MiB"),
        }
    }
}
impl Error for PlanError {}

impl VmPlan {
    /// Validates a host-side resource request and returns a byte-normalized plan.
    ///
    /// `backend: CpuBackend` is requested, not detected; `vcpus: u16` is a
    /// guest count; `ram_mib: u32` and `disk_mib: u32` are in mebibytes.
    /// No memory, CPUs or files are allocated, even when the plan is valid.
    ///
    /// # Errors
    ///
    /// Returns `PlanError` if one of the values exceeds its configured limit.
    ///
    /// ```
    /// use orbita_vm::{CpuBackend, VmPlan};
    /// let plan = VmPlan::new(CpuBackend::Kvm, 4, 512, 32)?;
    /// assert_eq!(plan.ram_bytes, 512 * 1024 * 1024);
    /// # Ok::<(), orbita_vm::PlanError>(())
    /// ```
    pub fn new(
        backend: CpuBackend,
        vcpus: u16,
        ram_mib: u32,
        disk_mib: u32,
    ) -> Result<Self, PlanError> {
        if !(1..=MAX_VCPUS).contains(&vcpus) {
            return Err(PlanError::Vcpus);
        }
        if !(MIN_RAM_MIB..=MAX_RAM_MIB).contains(&ram_mib) {
            return Err(PlanError::Ram);
        }
        let disk_bytes = u64::from(disk_mib) * MIB;
        disk::validate_capacity(disk_bytes).map_err(|_| PlanError::Disk)?;
        Ok(Self {
            backend,
            vcpus,
            ram_bytes: u64::from(ram_mib) * MIB,
            disk_bytes,
        })
    }
}

/// Host signals visible to an unprivileged process.
///
/// A device node is only an observation, not proof of hardware, permission,
/// acceleration, a Vulkan driver, or a usable passthrough setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostHints {
    /// OS identifier reported by the current Rust build.
    pub os: &'static str,
    /// Host architecture reported by the current Rust build.
    pub architecture: &'static str,
    /// Threads available to the process according to std, if obtainable.
    pub logical_threads: Option<usize>,
    /// Linux KVM device node is visible to this process.
    pub kvm_node_visible: bool,
    /// Linux DRM render node is visible to this process.
    pub drm_render_node_visible: bool,
    /// Linux legacy VFIO control node is visible to this process.
    pub vfio_node_visible: bool,
}

impl HostHints {
    /// Returns host identifiers and visible device-node hints without opening
    /// device nodes or probing hardware. This method has no arguments.
    ///
    /// ```
    /// assert_eq!(orbita_vm::HostHints::inspect().os, std::env::consts::OS);
    /// ```
    pub fn inspect() -> Self {
        let linux = cfg!(target_os = "linux");
        Self {
            os: std::env::consts::OS,
            architecture: std::env::consts::ARCH,
            logical_threads: thread::available_parallelism().ok().map(usize::from),
            kvm_node_visible: linux && Path::new("/dev/kvm").exists(),
            drm_render_node_visible: linux
                && std::fs::read_dir("/dev/dri").is_ok_and(|entries| {
                    entries.filter_map(Result::ok).any(|entry| {
                        entry
                            .file_name()
                            .to_str()
                            .is_some_and(|s| s.starts_with("renderD"))
                    })
                }),
            vfio_node_visible: linux && Path::new("/dev/vfio/vfio").exists(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_normalizes_guest_resource_units() {
        let vm = VmPlan::new(CpuBackend::Whp, 4, 512, 16).unwrap();
        assert_eq!(
            (vm.vcpus, vm.ram_bytes, vm.disk_bytes),
            (4, 512 * MIB, 16 * MIB)
        );
        assert_eq!(vm.backend.label(), "whp");
    }

    #[test]
    fn rejects_unsafe_or_out_of_policy_sizes() {
        let b = CpuBackend::Software;
        assert_eq!(VmPlan::new(b, 0, 512, 1), Err(PlanError::Vcpus));
        assert_eq!(VmPlan::new(b, 65, 512, 1), Err(PlanError::Vcpus));
        assert_eq!(VmPlan::new(b, 1, 255, 1), Err(PlanError::Ram));
        assert_eq!(VmPlan::new(b, 1, 16_385, 1), Err(PlanError::Ram));
        assert_eq!(VmPlan::new(b, 1, 512, 0), Err(PlanError::Disk));
        assert_eq!(VmPlan::new(b, 1, 512, 65_537), Err(PlanError::Disk));
    }
}
