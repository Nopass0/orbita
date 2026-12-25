//! Explicit QEMU reference runner with an isolated TCG test profile.

use crate::devices::{self, Profile};
use orbita_vm::{VmPlan, disk::DiskImage};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(super) mod arm;
pub(super) mod tuning;
use self::tuning::Engine;
mod boot_log;
mod freshness;
#[cfg(any(windows, test))]
mod windows_temp;

use self::boot_log::{BootLog, GUI_MARKER, PHONE_MARKER};

const MIB: u64 = 1024 * 1024;
const BOOT_TIMEOUT: Duration = Duration::from_secs(90);
const BOOT_LOG_LIMIT: u64 = 2 * MIB;
const EFI: &str = "x86_64-orbita-uefi/release/orbita-kernel.efi";
const PHONE_TARGET: &str = "target/orbita-vm-phone";
const PKG: &str = "target/orbita-pkg.img";
const QEMU_TEMP: &str = "qemu-temp";
static SESSION_ID: AtomicU64 = AtomicU64::new(0);

/// Desktop graphics profiles reuse the same EFI. The portrait shell
/// has a separate build tree and a software framebuffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Guest {
    #[default]
    Desktop,
    Phone,
    Virgl,
    Vulkan,
    Displays(u8),
}

impl Guest {
    fn kernel_args(self) -> &'static [&'static str] {
        match self {
            Self::Desktop | Self::Virgl | Self::Vulkan | Self::Displays(_) => &["kernel", "--locked"],
            Self::Phone => &["kernel", "--locked", "--features", "phone", "--target-dir", PHONE_TARGET],
        }
    }

    fn efi(self, root: &Path) -> PathBuf {
        let target = match self {
            Self::Desktop | Self::Virgl | Self::Vulkan | Self::Displays(_) => "target",
            Self::Phone => PHONE_TARGET,
        };
        root.join(target).join(EFI)
    }

    fn marker(self) -> &'static str {
        match self {
            Self::Desktop => GUI_MARKER,
            Self::Displays(1) => "Orbita OS: virtio-2d presented 1 heads",
            Self::Displays(2) => "Orbita OS: virtio-2d presented 2 heads",
            Self::Displays(3) => "Orbita OS: virtio-2d presented 3 heads",
            Self::Displays(_) => "Orbita OS: virtio-2d presented 4 heads",
            Self::Phone => PHONE_MARKER,
            Self::Vulkan => boot_log::VULKAN_MARKER,
            Self::Virgl => boot_log::VIRGL_MARKER,
        }
    }
}

/// Reserves a uniquely owned temporary directory; never reuses an existing one.
struct Session(PathBuf);

impl Session {
    /// Returns a new private directory under the host's temporary root.
    /// No caller-controlled image path is opened for writing.
    fn create() -> io::Result<Self> {
        let parent = env::temp_dir().canonicalize()?;
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let id = SESSION_ID.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!("orbita-vm-{}-{time:x}-{id:x}", std::process::id()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&path)?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("could not remove session {}: {error}", self.0.display());
        }
    }
}

/// A named setup, not a caller-provided free-form QEMU command.
struct Firmware {
    code: PathBuf,
    vars: PathBuf,
}

impl Firmware {
    /// Resolves an explicit code/vars pair or a known platform pair.
    /// Explicit values must be supplied together.
    fn locate(root: &Path) -> Result<Self, String> {
        match (
            env::var_os("ORBITA_VM_OVMF_CODE"),
            env::var_os("ORBITA_VM_OVMF_VARS"),
        ) {
            (Some(code), Some(vars)) => {
                return Ok(Self {
                    code: PathBuf::from(code),
                    vars: PathBuf::from(vars),
                });
            }
            (None, None) => (),
            _ => return Err("set both ORBITA_VM_OVMF_CODE and ORBITA_VM_OVMF_VARS".into()),
        }
        let staged = root.join("target/qemu-firmware");
        let staged = Self {
            code: staged.join("edk2-x86_64-code.fd"),
            vars: staged.join("edk2-vars.fd"),
        };
        if staged.code.is_file() && staged.vars.is_file() {
            return Ok(staged);
        }
        let windows_share = env::var_os("ORBITA_QEMU_SHARE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\qemu\share"));
        let windows = Self {
            code: windows_share.join("edk2-x86_64-code.fd"),
            vars: windows_share.join("edk2-i386-vars.fd"),
        };
        let linux = Self {
            code: "/usr/share/OVMF/OVMF_CODE_4M.fd".into(),
            vars: "/usr/share/OVMF/OVMF_VARS_4M.fd".into(),
        };
        [linux, windows]
            .into_iter()
            .find(|p| p.code.is_file() && p.vars.is_file())
            .ok_or_else(|| {
                "UEFI firmware pair not found; set ORBITA_VM_OVMF_CODE and ORBITA_VM_OVMF_VARS"
                    .into()
            })
    }
}

/// Reads a regular artifact of bounded size and stages a writable copy if needed.
/// Returns a diagnostic that names the source, never changes that source.
fn stage_file(source: &Path, destination: &Path, limit: u64) -> Result<(), String> {
    let action = || -> io::Result<()> {
        let before = fs::metadata(source)?;
        if !before.is_file() || before.len() == 0 || before.len() > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "expected a nonempty regular file within the artifact limit",
            ));
        }
        let input = fs::File::open(source)?;
        let opened = input.metadata()?;
        if !opened.is_file() || opened.len() != before.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "artifact changed while opening",
            ));
        }
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)?;
        let copied = io::copy(&mut input.take(limit + 1), &mut output)?;
        if copied != opened.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "artifact changed while copying",
            ));
        }
        Ok(())
    };
    action().map_err(|error| format!("could not stage {}: {error}", source.display()))
}

/// Obtains the QEMU executable; explicit relative paths are made absolute before
/// changing the child working directory. An unqualified name still uses PATH.
fn executable(root: &Path) -> PathBuf {
    if let Some(value) = env::var_os("QEMU_BIN") {
        let p = PathBuf::from(value);
        return if p.is_relative() && p.components().count() > 1 {
            root.join(p)
        } else {
            p
        };
    }
    let installed = Path::new(r"C:\Program Files\qemu\qemu-system-x86_64.exe");
    if cfg!(windows) && installed.is_file() {
        installed.into()
    } else {
        "qemu-system-x86_64".into()
    }
}

/// Builds only the two artifacts used by the reference runner in the repository.
/// It does not invoke the dev manager hot-reload route or use its disk.
fn build(root: &Path, guest: Guest) -> Result<(), String> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    for args in [
        guest.kernel_args(),
        &[
            "run",
            "--release",
            "--locked",
            "-p",
            "orbita-build",
            "--",
            "pack-all",
        ][..],
    ] {
        let status = Command::new(&cargo)
            .current_dir(root)
            // The packer expects each nested application to use its own target directory.
            .env_remove("CARGO_TARGET_DIR")
            .args(args)
            .status()
            .map_err(|error| format!("could not launch Cargo: {error}"))?;
        if !status.success() {
            return Err(format!("Cargo {} failed: {status}", args[0]));
        }
    }
    Ok(())
}

/// Constructs QEMU's argv. Paths visible in drive specifications are constant
/// session-relative filenames, so commas/spaces in parent paths are not syntax.
fn command(
    devices: Profile,
    root: &Path,
    session: &Path,
    child_temp: &Path,
    plan: VmPlan,
    guest: Guest,
    smoke: bool,
    network: bool,
    engine: Engine,
) -> Command {
    let mut child = Command::new(executable(root));
    // The whole directory belongs to Session and is reclaimed after Emulator
    // has waited for the child. Never sweep the parent's shared TEMP directory.
    child
        .current_dir(session)
        .env("TMP", child_temp)
        .env("TEMP", child_temp)
        .env("TMPDIR", child_temp);
    if let Some(data) = env::var_os("QEMU_DATA") {
        child.arg("-L").arg(root.join(data));
    }
    child
        .args([
            "-name",
            match guest {
                Guest::Desktop => "Orbita OS (QEMU)",
                Guest::Displays(_) => "Orbita VM (VirtIO displays)",
                Guest::Virgl => "Orbita VM (QEMU VirGL)",
                Guest::Vulkan => "Orbita VM (QEMU Vulkan / Venus)",
                Guest::Phone => "Orbita Phone (QEMU)",
            },
            "-machine",
            if guest == Guest::Vulkan {
                "q35,memory-backend=ram"
            } else {
                "q35"
            },
        ]);
    engine.attach(&mut child,network);
    child.arg("-smp")
        .arg(plan.vcpus.to_string())
        .arg("-m")
        .arg((plan.ram_bytes / MIB).to_string())
        .args([
            "-device",
            "virtio-rng-pci",
            "-monitor",
            "none",
            "-no-reboot",
            "-vga",
            if matches!(guest, Guest::Phone | Guest::Vulkan | Guest::Virgl | Guest::Displays(_)) {
                "none"
            } else {
                "std"
            },
            "-drive",
            "file=disk.img,format=raw,if=none,id=guestdisk",
            "-device",
            "ich9-ahci,id=orbita_ahci",
            "-device",
            "ide-hd,drive=guestdisk,bus=orbita_ahci.0",
            "-drive",
            "file=packages.img,format=raw,if=none,id=packages",
            "-device",
            "ide-hd,drive=packages,bus=orbita_ahci.1",
            "-drive",
            "if=pflash,format=raw,readonly=on,file=code.fd",
            "-drive",
            "if=pflash,format=raw,file=vars.fd",
            "-drive",
            "format=raw,file=fat:rw:esp",
        ]);
    if let Guest::Displays(count) = guest {
        child.arg("-device").arg(format!(
            "virtio-vga,id=video,max_outputs={count},xres=1280,yres=800"
        ));
        for n in 0..count {
            child.arg("-device").arg(format!(
                "virtio-tablet-pci,display=video,head={n},serial=orbita-panel-{n}"
            ));
        }
    } else {
        child.args(["-device", "virtio-tablet-pci"]);
    }
    let gpu = matches!(guest, Guest::Virgl | Guest::Vulkan);
    if guest == Guest::Vulkan {
        child.arg("-object").arg(format!(
            "memory-backend-memfd,id=ram,size={}M,share=on",
            plan.ram_bytes / MIB
        ));
    }
    if gpu {
        child.args([
            "-display",
            "sdl,gl=on",
            "-device",
            if guest == Guest::Vulkan {
                "virtio-vga-gl,venus=on,blob=on,hostmem=256M"
            } else {
                "virtio-vga-gl"
            },
        ]);
        if smoke {
            child
                .env("SDL_VIDEODRIVER", "offscreen")
                .env("EGL_PLATFORM", "surfaceless");
        }
    }
    if network {
        child.args(["-netdev", "user,id=net", "-device", "e1000,netdev=net"]);
    } else {
        child.args(["-net", "none"]);
    }
    if guest == Guest::Phone {
        child.args([
            "-device",
            "virtio-vga,id=video,max_outputs=1,xres=480,yres=1040",
        ]);
    }
    if smoke {
        if !gpu {
            child.args(["-display", "none"]);
        }
    }
    if smoke || devices.enabled() {
        child.args(["-serial", "file:serial.log"]);
    } else {
        child.args(["-serial", "stdio"]);
    }
    devices.configure(&mut child);
    child
}

/// Owns the emulator process until it has been reaped, including errors.
struct Emulator(Child);

impl Drop for Emulator {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// Polls a bounded serial capture until the selected renderer produces a frame.
/// On error the caller-owned process guard terminates the emulator.
fn verify_boot(emulator: &mut Emulator, log: &Path, guest: Guest, sensors: bool, audio: bool) -> Result<(), String> {
    let start = Instant::now();
    let mut scan = BootLog::new(guest).with_sensors(sensors).with_audio(audio);
    while start.elapsed() < BOOT_TIMEOUT {
        let ready = match fs::File::open(log) {
            Ok(mut file) => {
                let bytes = file.metadata().map_err(|error| error.to_string())?.len();
                scan.poll(&mut file, bytes, BOOT_LOG_LIMIT)
                    .map_err(|error| error.to_string())?
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(format!("could not read QEMU serial log: {error}")),
        };
        // An already observed backend failure cannot be hidden by a marker
        // emitted before the emulator exited.
        if let Some(status) = emulator.0.try_wait().map_err(|error| error.to_string())?
            && (!status.success() || !ready)
        {
            let phase = if ready { "after" } else { "before" };
            return Err(format!("QEMU exited {phase} the guest marker: {status}"));
        }
        if ready {
            println!("guest confirmed: {}", guest.marker());
            if sensors {
                println!("guest confirmed: {}", boot_log::SAMPLE);
            }
            if audio {
                println!("guest confirmed: {}", boot_log::PCM);
            }
            return Ok(());
        }
        thread::sleep(Duration::from_millis(150));
    }
    Err(format!(
        "Orbita boot not confirmed within {} seconds (expected {}{})",
        BOOT_TIMEOUT.as_secs(), guest.marker(), if sensors { " and a sensor sample" } else { "" }
    ))
}

/// Boots a reference guest with the validated vCPUs/RAM and a fresh bounded disk.
/// `build_first` refreshes the artifacts, `smoke` stops after the first matching guest frame.
/// Networking is opt-in via user-mode NAT, with no forwarded ports.
/// Retain a requested diagnostics stream independently of the VM session.
/// A guest cannot choose paths. Never overwrite a file, including a symlink,
/// and bound the data copied to persistent storage.
fn keep_usb(session: &Path, root: &Path) -> io::Result<Option<PathBuf>> {
    let source = fs::File::open(session.join("usb-debug.log"))?;
    if source.metadata()?.len() == 0 {
        return Ok(None);
    }
    let path = root.join(session.file_name().expect("private VM directory"))
        .with_extension("usb.log");
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.open(&path)?;
    io::copy(&mut source.take(16 * MIB), &mut out)?;
    Ok(Some(path))
}

pub(super) fn launch(tuning: tuning::Tuning, plan: VmPlan, build_first: bool, guest: Guest, smoke: bool, network: bool, profile: Profile, camera: Option<crate::camera::Choice>, audio: Option<crate::audio::Output>) -> Result<(), String> {
    let root = env::current_dir().map_err(|error| error.to_string())?;
    let engine = tuning.resolve(guest, &executable(&root))?;
    let kernel = guest.efi(&root);
    freshness::report(&root, build_first, &[&kernel, &root.join(PKG)]);
    let firmware = Firmware::locate(&root)?;
    let temp =
        Session::create().map_err(|error| format!("could not create VM session: {error}"))?;
    for (source, target) in [(firmware.code, "code.fd"), (firmware.vars, "vars.fd")] {
        stage_file(&root.join(source), &temp.0.join(target), 32 * MIB)?;
    }
    if build_first {
        build(&root, guest)?;
    }
    let child_temp = temp.0.join(QEMU_TEMP);
    fs::create_dir(&child_temp)
        .map_err(|error| format!("could not create QEMU temporary directory: {error}"))?;
    // Keep Session's canonical path for cleanup; QEMU appends a normal slash.
    #[cfg(windows)]
    let child_temp = windows_temp::for_qemu(&child_temp)
        .map_err(|error| format!("could not prepare Windows QEMU temporary path: {error}"))?;
    let boot_dir = temp.0.join("esp/EFI/BOOT");
    fs::create_dir_all(&boot_dir).map_err(|error| error.to_string())?;
    stage_file(&kernel, &boot_dir.join("BOOTX64.EFI"), 64 * MIB)?;
    if let Some(mode) = &tuning.mode {
        fs::write(temp.0.join("esp/orbita-mode.txt"), mode).map_err(|e| format!("cannot stage GOP mode: {e}"))?;
        println!("desktop-resolution={mode}");
    }
    stage_file(&root.join(PKG), &temp.0.join("packages.img"), 512 * MIB)?;
    let disk = temp.0.join("disk.img");
    let image = DiskImage::create_orbitafs(&disk, plan.disk_bytes)
        .map_err(|error| format!("could not create temporary guest disk: {error}"))?;
    println!(
        "backend=reference-qemu-{} vcpus={} ram_mib={} disk_bytes={}",
        engine.label(),
        plan.vcpus,
        plan.ram_bytes / MIB,
        image.capacity()
    );
    println!("network={}", if network { "e1000-user (DHCP + DNS)" } else { "off (add --network for web access)" });
    if let Guest::Displays(count) = guest {
        println!("profile=desktop scanout=virtio-2d displays={count} input=per-panel");
    }
    if guest == Guest::Phone {
        println!("profile=phone input=virtio-tablet-pci scanout=virtio-2d screen=480x1040");
    }
    if profile.usb_debug {
        println!("usb=xhci-ftdi enable-in-guest=developer log={}", temp.0.join("usb-debug.log").display());
    }
    drop(image);
    let camera_worker;
    let sensor_worker;
    {
        let mut cmd = command(profile, &root, &temp.0, &child_temp, plan, guest, smoke, network, engine);
        if let Some(output) = audio {
            output.attach(&mut cmd, smoke, false);
        }
        let sensors = profile.sensors.map(|mode| {
            mode.attach(&mut cmd, &temp.0, profile.enabled())
        }).transpose()?;
        let endpoint = camera.map(|input| {
            input.attach(&mut cmd, &temp.0, profile.enabled() || sensors.is_some())
        }).transpose()?;
        let child = cmd.spawn()
            .map_err(|error| {
                format!("could not start QEMU reference backend: {error}; check QEMU_BIN or PATH")
            })?;
        let mut emulator = Emulator(child);
        camera_worker = endpoint.map(|device| device.start()).transpose()?;
        let (controls, worker) = sensors.map(|device| device.start()).transpose()?.unzip();
        sensor_worker = worker;
        devices::start(&mut emulator.0, profile, controls)?;
        if smoke {
            let serial = temp.0.join("serial.log");
            verify_boot(&mut emulator, &serial, guest, profile.sensors.is_some(), audio.is_some())?;
            if let Some(mode) = &tuning.mode {
                let mut data = Vec::new();
                fs::File::open(serial).and_then(|log| log.take(BOOT_LOG_LIMIT).read_to_end(&mut data))
                    .map_err(|e| format!("cannot check GOP mode: {e}"))?;
                let expected=format!("selected GOP mode {mode} (orbita-mode.txt)");
                if !String::from_utf8_lossy(&data).contains(&expected) {
                    return Err(format!("firmware did not select requested GOP mode {mode}"));
                }
                println!("verified-gop={mode}");
            }
        } else {
            let status = emulator.0.wait().map_err(|error| error.to_string())?;
            if !status.success() {
                return Err(format!("QEMU reference backend exited: {status}"));
            }
        }
    }
    if let Some(worker) = sensor_worker {
        worker.finish()?;
    }
    if let Some(worker) = camera_worker {
        worker.finish()?;
    }
    if profile.usb_debug && !smoke {
        if let Some(path) = keep_usb(&temp.0, &root.join("target"))
            .map_err(|e| format!("cannot save USB diagnostics: {e}"))?
        {
            println!("usb-log={}", path.display());
        }
    }
    let length = fs::metadata(&disk)
        .map_err(|error| error.to_string())?
        .len();
    if length != plan.disk_bytes {
        return Err(format!("unexpected guest disk size: {length} bytes"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_vm::CpuBackend;

    #[test]
    fn qemu_arguments_use_real_limits_and_only_session_storage() {
        let root = env::current_dir().unwrap();
        let session = root.join("staging, with spaces");
        let plan = VmPlan::new(CpuBackend::Software, 3, 640, 12).unwrap();
        let scratch = session.join(QEMU_TEMP);
        let c = command(Profile::parse(&[],false).unwrap().0, &root, &session, &scratch, plan, Guest::Desktop, true, false, Engine::Tcg);
        let args: Vec<_> = c
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        for pair in [
            ["-accel", "tcg"],
            ["-cpu", "qemu64"],
            ["-m", "640"],
            ["-smp", "3"],
            ["-display", "none"],
            ["-net", "none"],
        ] {
            assert!(args.windows(2).any(|w| w == pair));
        }
        assert_eq!(args.iter().filter(|s| *s == "-cpu").count(), 1);
        assert_eq!(c.get_current_dir(), Some(session.as_path()));
        for key in ["TMP", "TEMP", "TMPDIR"] {
            let value = c.get_envs().find_map(|(k,v)| (k == key).then_some(v).flatten());
            assert_eq!(value, Some(scratch.as_os_str()));
        }
        let drives: Vec<_> = args
            .windows(2)
            .filter(|w| w[0] == "-drive")
            .map(|w| &w[1])
            .collect();
        assert_eq!(drives.len(), 5);
        assert!(drives.iter().any(|s| s.starts_with("file=disk.img,")));
        assert!(drives.iter().any(|s| s.starts_with("file=packages.img,")));
        assert!(drives.iter().all(|s| !s.contains("with spaces")));
    }

    #[test]
    fn network_opt_in_attaches_one_nic_and_entropy_without_forwarding_ports() {
        let session = Path::new("session");
        let plan = VmPlan::new(CpuBackend::Software, 2, 512, 32).unwrap();
        for guest in [Guest::Desktop, Guest::Phone, Guest::Virgl, Guest::Vulkan, Guest::Displays(2)] {
            let c = command(Profile::parse(&[],false).unwrap().0, Path::new("repo"), session, &session.join(QEMU_TEMP), plan, guest, true, true, Engine::Tcg);
            let args: Vec<_> = c.get_args().map(|s| s.to_string_lossy()).collect();
            for pair in [
                ["-device", "virtio-rng-pci"],
                ["-netdev", "user,id=net"],
                ["-cpu", "qemu64,+rdrand"],
                ["-device", "e1000,netdev=net"],
            ] {
                assert_eq!(args.windows(2).filter(|w| *w == pair).count(), 1);
            }
            assert_eq!(args.iter().filter(|s| *s == "-cpu").count(), 1);
            assert!(!args.iter().any(|s| s == "-net" || s.contains("fwd=")));
        }
    }

    #[test]
    fn graphics_uses_a_single_display_and_offscreen_smoke() {
        let session = Path::new("session");
        let plan = VmPlan::new(CpuBackend::Software, 4, 896, 32).unwrap();
        for guest in [Guest::Vulkan, Guest::Virgl] {
            for smoke in [false, true] {
                let c = command(Profile::parse(&[],false).unwrap().0,
                    Path::new("repo"),
                    session,
                    &session.join(QEMU_TEMP),
                    plan,
                    guest,
                    smoke,
                    false,
                    Engine::Tcg,
                );
                let args: Vec<_> = c.get_args().map(|s| s.to_string_lossy()).collect();
                assert_eq!(args.iter().filter(|s| *s == "-display").count(), 1);
                assert!(args.windows(2).any(|p| p == ["-display", "sdl,gl=on"]));
                assert!(args.windows(2).any(|p| p == ["-vga", "none"]));
                assert_eq!(
                    args.iter().any(|s| s.contains("venus=on")),
                    guest == Guest::Vulkan
                );
                assert_eq!(
                    args.iter().any(|s| s.contains("size=896M,share=on")),
                    guest == Guest::Vulkan
                );
                assert_eq!(
                    c.get_envs()
                        .any(|(k, v)| k == "SDL_VIDEODRIVER" && v.unwrap() == "offscreen"),
                    smoke
                );
            }
        }
    }

    #[test]
    fn display_launch_binds_one_absolute_pointer_per_head() {
        let root = Path::new("repo");
        let session = Path::new("session");
        let plan = VmPlan::new(CpuBackend::Software, 4, 768, 32).unwrap();
        for count in 1..=4 {
            let kind = Guest::Displays(count);
            let c = command(Profile::parse(&[],false).unwrap().0, root, session, &session.join(QEMU_TEMP), plan, kind, true, false, Engine::Tcg);
            let args: Vec<_> = c.get_args().map(|s| s.to_string_lossy()).collect();
            assert!(args.windows(2).any(|w| w == ["-vga", "none"]));
            assert_eq!(args.iter().filter(|s| s.starts_with("virtio-tablet-pci")).count(), count as usize);
            assert!(args.iter().any(|s| s.contains(&format!("max_outputs={count}"))));
            for n in 0..count {
                let binding = format!("virtio-tablet-pci,display=video,head={n},serial=orbita-panel-{n}");
                assert_eq!(args.iter().filter(|s| **s == binding).count(), 1);
            }
            assert_eq!(kind.kernel_args(), Guest::Desktop.kernel_args());
            assert_eq!(kind.efi(root), Guest::Desktop.efi(root));
        }
    }

    #[test]
    fn phone_uses_a_separate_kernel_and_single_absolute_pointer() {
        let guest = Guest::Phone;
        let root = Path::new("repo");
        let session = Path::new("session");
        let plan = VmPlan::new(CpuBackend::Software, 2, 512, 32).unwrap();
        assert_eq!(Guest::Desktop.efi(root), root.join("target").join(EFI));
        assert_eq!(guest.efi(root), root.join(PHONE_TARGET).join(EFI));
        assert!(guest.kernel_args().windows(2).any(|p| p == ["--features", "phone"]));
        assert!(guest.kernel_args().windows(2).any(|p| p == ["--target-dir", PHONE_TARGET]));
        for smoke in [true, false] {
            let c = command(Profile::parse(&[],true).unwrap().0, root, session, &session.join(QEMU_TEMP), plan, guest, smoke, false, Engine::Tcg);
            let args: Vec<_> = c.get_args().map(|s| s.to_string_lossy()).collect();
            for pair in [
                ["-device", "virtio-tablet-pci"],
                ["-vga", "none"],
                ["-device", "virtio-vga,id=video,max_outputs=1,xres=480,yres=1040"],
                ["-net", "none"],
                ["-serial","file:serial.log"],
                ["-device","virtserialport,bus=handset.0,nr=1,name=org.orbita.modem.sim.v1,chardev=at"],
            ] {
                assert_eq!(args.windows(2).filter(|w| *w == pair).count(), 1);
            }
            assert_eq!(args.windows(2).any(|p| p == ["-display", "none"]), smoke);
            assert_eq!(c.get_current_dir(), Some(session));
        }
    }

    #[test]
    fn usb_debug_is_a_dedicated_phone_device_and_never_overwrites_files() {
        let flag = String::from("--usb-debug");
        assert!(Profile::parse(core::slice::from_ref(&flag), false).is_err());
        assert!(Profile::parse(&[flag.clone(), flag.clone()], true).is_err());
        let (profile, rest) = Profile::parse(&[flag, "--sim=off".into(), "--battery=none".into()], true).unwrap();
        assert!(profile.usb_debug && rest.is_empty());
        let mut qemu = Command::new("qemu");
        profile.configure(&mut qemu);
        let arguments: Vec<_> = qemu.get_args().map(|a| a.to_str().unwrap()).collect();
        assert!(arguments.contains(&"qemu-xhci,id=debugusb,p2=1,p3=0"));
        assert!(arguments.contains(&"file,id=diag,path=usb-debug.log"));
        assert!(arguments.contains(&"usb-serial,bus=debugusb.0,port=1,chardev=diag,always-plugged=on"));
        let session = Session::create().unwrap();
        let output = Session::create().unwrap();
        let log = session.0.join("usb-debug.log");
        fs::write(&log, []).unwrap();
        assert_eq!(keep_usb(&session.0, &output.0).unwrap(), None);
        let sample = b"ORB/1 t=4200 fps=60 ui_us=53 render_us=300\r\n";
        fs::write(&log, sample).unwrap();
        let path = keep_usb(&session.0, &output.0).unwrap().unwrap();
        fs::write(&log, b"later").unwrap();
        assert_eq!(keep_usb(&session.0, &output.0).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(path).unwrap(), sample);
    }

    #[test]
    fn dropping_session_reclaims_child_temp_only() {
        let outer = Session::create().unwrap();
        let marker = outer.0.join("host-temp-marker");
        fs::write(&marker, b"leave me alone").unwrap();
        let path = outer.0.join("inner-session");
        fs::create_dir(&path).unwrap();
        let private = Session(path.clone());
        let scratch = private.0.join(QEMU_TEMP);
        fs::create_dir(&scratch).unwrap();
        fs::write(scratch.join("qemu-test-file"), b"temporary").unwrap();
        drop(private);
        assert!(!path.exists());
        assert_eq!(fs::read(marker).unwrap(), b"leave me alone");
    }

    #[cfg(unix)]
    #[test]
    fn serial_marker_does_not_mask_a_nonzero_emulator_exit() {
        let session = Session::create().unwrap();
        let log = session.0.join("serial.log");
        for (code, marker, expected) in [
            (17, true, Some("exited after the guest marker")),
            (17, false, Some("exited before the guest marker")),
            (0, false, Some("exited before the guest marker")),
            (0, true, None),
        ] {
            let mut child = Emulator(
                Command::new("sh")
                    .args(["-c", "exit \"$1\"", "orbita-vm-test", &code.to_string()])
                    .spawn()
                    .unwrap(),
            );
            assert_eq!(child.0.wait().unwrap().code(), Some(code));
            fs::write(&log, if marker { GUI_MARKER } else { "booting" }).unwrap();
            match expected {
                Some(message) => assert!(verify_boot(&mut child, &log, Guest::Desktop, false, false).unwrap_err().contains(message)),
                None => verify_boot(&mut child, &log, Guest::Desktop, false, false).unwrap(),
            }
        }
    }

    #[test]
    fn staging_refuses_large_files_and_does_not_modify_source() {
        let temp = Session::create().unwrap();
        let source = temp.0.join("source");
        let dest = temp.0.join("dest");
        fs::write(&source, b"original").unwrap();
        assert!(stage_file(&source, &dest, 4).is_err());
        assert!(!dest.exists());
        stage_file(&source, &dest, 20).unwrap();
        fs::write(&dest, b"changed").unwrap();
        assert!(stage_file(&source, &dest, 20).is_err());
        assert_eq!(fs::read(source).unwrap(), b"original");
        assert_eq!(fs::read(dest).unwrap(), b"changed");
    }
}
