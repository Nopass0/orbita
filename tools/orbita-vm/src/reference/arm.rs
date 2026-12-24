//! Standalone ARM64 board. The x86 firmware, disk and PCI devices are not
//! part of this profile. Only the optional user-mode NIC can reach the host.
use super::{
    BOOT_LOG_LIMIT, BOOT_TIMEOUT, DiskImage, Emulator, MIB, Profile, QEMU_TEMP, Session, VmPlan,
    devices,
};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
mod image;
pub(crate) use image::build;

#[derive(Debug)]
struct Options {
    profile: Profile,
    camera: Option<crate::camera::Choice>,
    audio: Option<crate::audio::Output>,
    smoke: bool,
    network: bool,
    cpus: u16,
}

fn parse(plan: VmPlan, rest: &[String]) -> Result<Options, String> {
    if !(1..=4).contains(&plan.vcpus)
        || !(384..=1024).contains(&(plan.ram_bytes / MIB))
        || plan.disk_bytes > 256 * MIB
    {
        return Err(
            "ARM64 virt supports 1..4 CPUs, 384..1024 MiB RAM and 1..256 MiB of storage".into(),
        );
    }
    let (audio, rest) = crate::audio::Output::extract(rest)?;
    let (camera, rest) = crate::camera::Choice::extract(&rest)?;
    let (profile, flags) = Profile::parse(&rest, true)?;
    let mut arm = false;
    let mut smoke = false;
    let mut network = false;
    for f in &flags {
        match f.as_str() {
            "--phone-arm64" if !arm => arm = true,
            "--smoke" if !smoke => smoke = true,
            "--network" if !network => network = true,
            _ => return Err(format!("unknown or duplicate ARM64 option: {f}")),
        }
    }
    if !arm || profile.usb_debug {
        return Err("ARM64 requires --phone-arm64, without PCI or USB devices".into());
    }
    Ok(Options {
        cpus: plan.vcpus,
        profile,
        camera,
        audio,
        smoke,
        network,
    })
}

fn executable(root: &Path) -> PathBuf {
    let path =
        PathBuf::from(env::var_os("QEMU_ARM_BIN").unwrap_or_else(|| "qemu-system-aarch64".into()));
    if path.is_relative() && path.components().count() > 1 {
        root.join(path)
    } else {
        path
    }
}

fn command(
    root: &Path,
    temp: &Path,
    child_temp: &Path,
    plan: VmPlan,
    options: &Options,
) -> Command {
    let mut cmd = Command::new(executable(root));
    cmd.current_dir(temp)
        .env("TMPDIR", child_temp)
        .env("TMP", child_temp)
        .env("TEMP", child_temp)
        .args([
            "-machine",
            "virt,gic-version=2,highmem=off",
            "-accel",
            "tcg",
            "-cpu",
            "cortex-a72",
            "-smp",
        ])
        .arg(plan.vcpus.to_string())
        .arg("-m")
        .arg((plan.ram_bytes / MIB).to_string())
        .args([
            "-nodefaults",
            "-global",
            "virtio-mmio.force-legacy=false",
            "-no-reboot",
            "-kernel",
            "phone.Image",
            "-device",
            "virtio-gpu-device,xres=480,yres=1040",
            "-device",
            "virtio-tablet-device",
            "-device",
            "virtio-keyboard-device",
            "-drive",
            "if=none,file=phone.img,format=raw,id=phone",
            "-device",
            "virtio-blk-device,drive=phone",
            "-device",
            "virtio-rng-device",
            "-serial",
            "file:serial.log",
            "-monitor",
            "none",
        ]);
    if options.smoke {
        cmd.args(["-display", "none"]);
    }
    if let Some(output) = options.audio {
        output.attach(&mut cmd, options.smoke, true);
    }
    if options.network {
        cmd.args([
            "-netdev",
            "user,id=phone_net",
            "-device",
            "virtio-net-device,netdev=phone_net",
        ]);
    } else {
        cmd.args(["-nic", "none"]);
    }
    if options.profile.enabled() || options.profile.sensors.is_some() || options.camera.is_some() {
        cmd.args(["-device", "virtio-serial-device,id=handset,max_ports=4"]);
        options.profile.attach_modem(&mut cmd);
    }
    cmd
}

fn markers(log: &str, options: &Options) -> Result<bool, String> {
    if log.contains("ARM64 fault")
        || log.contains("ARM64 panic")
        || log.contains("incomplete")
        || log.contains("ARM64 serial disconnected")
        || log.contains("ARM64 serial unavailable")
        || (options.audio.is_some()
            && (log.contains("VirtIO Sound disabled") || log.contains("ARM64 no PCM output")))
        || log.contains("flushed=false")
        || log.matches("Orbita Phone ARM64 EL1").count() > 1
    {
        return Err(format!("ARM64 guest failure\n{log}"));
    }
    let cpus = format!("ARM64 CPUs online={}", options.cpus);
    Ok([
        "Orbita Phone ARM64 EL1",
        "WFI=true",
        "ARM64 first frame 480x1040",
        "abs=true",
        "abs=false",
        "ARM64 virtio-rng online=true",
        "ARM64 OrbitaFS restored=0 failed=0",
        "flushed=true",
    ]
    .into_iter()
    .all(|x| log.contains(x))
        && log.lines().any(|line| line == cpus)
        && (options.audio.is_none()
            || log.contains("ARM64 VirtIO Sound PCM 48000 Hz stereo stream="))
        && (!options.network || log.contains("ARM64 DHCP bound"))
        && (options.profile.sensors.is_none()
            || log.contains("ARM64 sensor samples available=true"))
        && (options.camera.is_none() || log.contains("ARM64 camera connected=true"))
        && (!options.profile.enabled() || log.contains("ARM64 modem response")))
}

fn verify(emulator: &mut Emulator, path: &Path, options: &Options) -> Result<(), String> {
    let start = Instant::now();
    let mut log = String::new();
    while start.elapsed() < BOOT_TIMEOUT {
        if let Some(status) = emulator.0.try_wait().map_err(|e| e.to_string())? {
            return Err(format!(
                "ARM64 emulator stopped unexpectedly: {status}\n{log}"
            ));
        }
        match fs::File::open(path) {
            Ok(file) => {
                log.clear();
                let n = file
                    .take(BOOT_LOG_LIMIT + 1)
                    .read_to_string(&mut log)
                    .map_err(|e| e.to_string())?;
                if n as u64 > BOOT_LOG_LIMIT {
                    return Err("ARM64 log limit exceeded".into());
                }
                if markers(&log, options)? {
                    if let Some(code) = emulator.0.try_wait().map_err(|e| e.to_string())? {
                        return Err(format!("ARM64 stopped during boot: {code}"));
                    }
                    println!("{log}ARM64 guest confirmed");
                    return Ok(());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(format!("ARM64 boot log: {e}")),
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    Err(format!("ARM64 boot timeout\n{log}"))
}

pub(crate) fn launch(plan: VmPlan, build_first: bool, rest: &[String]) -> Result<(), String> {
    let options = parse(plan, rest)?;
    let root = env::current_dir().map_err(|e| e.to_string())?;
    let kernel = root.join(image::IMAGE);
    super::freshness::report(&root, build_first, &[&kernel]);
    if build_first {
        build()?;
    }
    let temp = Session::create().map_err(|e| e.to_string())?;
    let child_temp = temp.0.join(QEMU_TEMP);
    fs::create_dir(&child_temp).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let child_temp = super::windows_temp::for_qemu(&child_temp).map_err(|e| e.to_string())?;
    image::stage(&kernel, &temp.0.join("phone.Image"))?;
    let disk = temp.0.join("phone.img");
    DiskImage::create_orbitafs(&disk, plan.disk_bytes)
        .map_err(|e| format!("ARM64 temp disk: {e}"))?;
    println!(
        "profile=phone-arm64 board=virt vcpus={} ram_mib={} disk_bytes={} temporary=true screen=480x1040",
        plan.vcpus,
        plan.ram_bytes / MIB,
        plan.disk_bytes
    );
    let sensor_worker;
    let camera_worker;
    {
        let mut cmd = command(&root, &temp.0, &child_temp, plan, &options);
        let sensors = options
            .profile
            .sensors
            .map(|mode| mode.attach(&mut cmd, &temp.0, true))
            .transpose()?;
        let camera = options
            .camera
            .as_ref()
            .map(|choice| choice.attach(&mut cmd, &temp.0, true))
            .transpose()?;
        let child = cmd.spawn().map_err(|e| {
            format!("cannot start qemu-system-aarch64: {e}. Check QEMU_ARM_BIN or PATH")
        })?;
        let mut emulator = Emulator(child);
        let (controls, worker) = sensors.map(|device| device.start()).transpose()?.unzip();
        sensor_worker = worker;
        camera_worker = camera.map(|device| device.start()).transpose()?;
        devices::start(&mut emulator.0, options.profile, controls)?;
        if options.smoke {
            verify(&mut emulator, &temp.0.join("serial.log"), &options)?;
        } else {
            let status = emulator.0.wait().map_err(|e| e.to_string())?;
            if !status.success() {
                return Err(format!("ARM64 emulator exited: {status}"));
            }
        }
    }
    if let Some(worker) = sensor_worker {
        worker.finish()?;
    }
    if let Some(worker) = camera_worker {
        worker.finish()?;
    }
    if fs::metadata(disk).map_err(|e| e.to_string())?.len() != plan.disk_bytes {
        return Err("ARM64 volume length changed".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan(cpu: u16, ram: u32, disk: u32) -> VmPlan {
        VmPlan::new(orbita_vm::CpuBackend::Software, cpu, ram, disk).unwrap()
    }
    fn flags(extra: &[&str]) -> Vec<String> {
        std::iter::once("--phone-arm64")
            .chain(extra.iter().copied())
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn rejects_incompatible_firmware_and_resources() {
        for p in [
            plan(5, 512, 32),
            plan(1, 383, 32),
            plan(1, 1025, 32),
            plan(1, 512, 257),
        ] {
            assert!(parse(p, &flags(&[])).is_err());
        }
        for flag in [
            "--phone",
            "--phone-arm64",
            "--vulkan",
            "--displays=1",
            "--usb-debug",
        ] {
            assert!(parse(plan(1, 512, 32), &flags(&[flag])).is_err());
        }
        for p in [plan(1, 384, 1), plan(4, 1024, 256)] {
            assert!(parse(p, &flags(&["--smoke", "--network"])).is_ok());
        }
    }

    #[test]
    fn private_volume_and_network_opt_in() {
        let a = Path::new("launcher,root");
        let plan = plan(3, 480, 8);
        for net in [true, false] {
            let extra: &[&str] = if net {
                &["--network", "--smoke"]
            } else {
                &["--sim=off", "--battery=none"]
            };
            let o = parse(plan, &flags(extra)).unwrap();
            let cmd = command(a, a, a, plan, &o);
            let args = cmd
                .get_args()
                .map(|s| s.to_str().unwrap())
                .collect::<Vec<_>>();
            assert!(args.windows(2).any(|p| p == ["-smp", "3"]));
            assert!(args.contains(&"480"));
            assert!(args.contains(&"phone.Image"));
            assert!(args.contains(&"virtio-gpu-device,xres=480,yres=1040"));
            assert_eq!(args.contains(&"-nic"), !net);
            assert_eq!(args.contains(&"-netdev"), net);
            assert_eq!(args.contains(&"-chardev"), net);
            assert_eq!(args.contains(&"-display"), net);
            assert!(!args.iter().any(|v| v.contains("hostfwd")
                || v.contains("launcher,root")
                || v.contains("pflash")));
        }
    }

    #[test]
    fn virtual_camera_and_sensors_can_run_separately_from_the_modem() {
        let plan = plan(1, 384, 64);
        let path = Path::new("session");
        for extra in [
            vec!["--sim=off", "--battery=none", "--camera"],
            vec!["--sim=off", "--battery=none", "--sensors=night"],
            vec!["--camera", "--sensors", "--sim=5g"],
        ] {
            let profile = parse(plan, &flags(&extra)).unwrap();
            let cmd = command(path, path, path, plan, &profile);
            let args = cmd
                .get_args()
                .filter_map(|s| s.to_str())
                .collect::<Vec<_>>();
            assert_eq!(
                args.iter()
                    .filter(|a| a.starts_with("virtio-serial-device,"))
                    .count(),
                1
            );
            assert_eq!(
                args.iter().any(|a| a.contains("org.orbita.modem.sim.v1")),
                profile.profile.enabled()
            );
            assert!(
                !args
                    .iter()
                    .any(|a| a.contains("virtconsole") || a.contains("nr=0") || a.contains("pci"))
            );
        }
        for bad in [["--camera", "--camera"], ["--sensors", "--sensors=desk"]] {
            assert!(parse(plan, &flags(&bad)).is_err());
        }
    }

    #[test]
    fn smoke_requires_enabled_devices_and_no_fault() {
        let opt = parse(plan(1, 512, 32), &flags(&["--smoke", "--network"])).unwrap();
        let mut log = String::from(
            "Orbita Phone ARM64 EL1\nWFI=true\nabs=true\nabs=false\nARM64 virtio-rng online=true\nARM64 OrbitaFS restored=0 failed=0\nARM64 first frame 480x1040\nflushed=true\n",
        );
        assert!(!markers(&log, &opt).unwrap());
        log.push_str("ARM64 DHCP bound\n");
        assert!(!markers(&log, &opt).unwrap());
        log.push_str("ARM64 modem response\n");
        assert!(!markers(&log, &opt).unwrap());
        assert!(!markers(&format!("{log}ARM64 CPUs online=10\n"), &opt).unwrap());
        log.push_str("ARM64 CPUs online=1\n");
        assert!(markers(&log, &opt).unwrap());
        let media = parse(plan(1, 512, 32), &flags(&["--camera", "--sensors"])).unwrap();
        let sensor = format!("{log}ARM64 sensor samples available=true\n");
        assert!(!markers(&sensor, &media).unwrap());
        assert!(markers(&format!("{sensor}ARM64 camera connected=true"), &media).unwrap());
        let audio = parse(plan(1, 512, 32), &flags(&["--smoke", "--audio"])).unwrap();
        assert!(!markers(&log, &audio).unwrap());
        assert!(
            markers(
                &format!("{log}ARM64 VirtIO Sound PCM 48000 Hz stereo stream=0"),
                &audio
            )
            .unwrap()
        );
        assert!(markers(&format!("{log}ARM64 no PCM output"), &audio).is_err());
        assert!(markers(&format!("{log}ARM64 fault"), &opt).is_err());
        assert!(markers(&format!("{log}{log}"), &opt).is_err());
    }
}
