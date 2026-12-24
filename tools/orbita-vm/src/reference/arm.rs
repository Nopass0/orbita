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
    process::{Command, Stdio},
    time::{Duration, Instant},
};
mod image;
pub(crate) use image::build;

#[derive(Clone, Copy, Debug)]
struct Options {
    profile: Profile,
    smoke: bool,
    network: bool,
}

fn parse(plan: VmPlan, rest: &[String]) -> Result<Options, String> {
    if plan.vcpus != 1
        || !(384..=1024).contains(&(plan.ram_bytes / MIB))
        || plan.disk_bytes > 256 * MIB
    {
        return Err(
            "ARM64 virt supports 1 CPU, 384..1024 MiB RAM and 1..256 MiB of storage".into(),
        );
    }
    let (profile, flags) = Profile::parse(rest, true)?;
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
    if !arm || profile.usb_debug || profile.sensors.is_some() {
        return Err("ARM64 requires --phone-arm64, without PCI or USB devices".into());
    }
    Ok(Options {
        profile,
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

fn command(root: &Path, temp: &Path, child_temp: &Path, plan: VmPlan, options: Options) -> Command {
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
            "1",
            "-m",
        ])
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
    if options.profile.enabled() {
        cmd.args([
            "-device",
            "virtio-serial-device,id=handset,max_ports=2",
            "-chardev",
            "stdio,id=at,signal=off",
            "-device",
            "virtconsole,bus=handset.0,nr=0,chardev=at",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    }
    cmd
}

fn markers(log: &str, options: Options) -> Result<bool, String> {
    if log.contains("ARM64 fault")
        || log.contains("ARM64 panic")
        || log.contains("incomplete")
        || log.contains("flushed=false")
        || log.matches("Orbita Phone ARM64 EL1").count() > 1
    {
        return Err(format!("ARM64 guest failure\n{log}"));
    }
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
        && (!options.network || log.contains("ARM64 DHCP bound"))
        && (!options.profile.enabled() || log.contains("ARM64 modem response")))
}

fn verify(emulator: &mut Emulator, path: &Path, options: Options) -> Result<(), String> {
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
    if build_first {
        build()?;
    }
    let temp = Session::create().map_err(|e| e.to_string())?;
    let child_temp = temp.0.join(QEMU_TEMP);
    fs::create_dir(&child_temp).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let child_temp = super::windows_temp::for_qemu(&child_temp).map_err(|e| e.to_string())?;
    image::stage(&root.join(image::IMAGE), &temp.0.join("phone.Image"))?;
    let disk = temp.0.join("phone.img");
    DiskImage::create_orbitafs(&disk, plan.disk_bytes)
        .map_err(|e| format!("ARM64 temp disk: {e}"))?;
    println!(
        "profile=phone-arm64 board=virt vcpus=1 ram_mib={} disk_bytes={} temporary=true screen=480x1040",
        plan.ram_bytes / MIB,
        plan.disk_bytes
    );
    {
        let child = command(&root, &temp.0, &child_temp, plan, options)
            .spawn()
            .map_err(|e| {
                format!("cannot start qemu-system-aarch64: {e}. Check QEMU_ARM_BIN or PATH")
            })?;
        let mut emulator = Emulator(child);
        devices::start(&mut emulator.0, options.profile, None)?;
        if options.smoke {
            verify(&mut emulator, &temp.0.join("serial.log"), options)?;
        } else {
            let status = emulator.0.wait().map_err(|e| e.to_string())?;
            if !status.success() {
                return Err(format!("ARM64 emulator exited: {status}"));
            }
        }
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
            plan(2, 512, 32),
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
        for p in [plan(1, 384, 1), plan(1, 1024, 256)] {
            assert!(parse(p, &flags(&["--smoke", "--network"])).is_ok());
        }
    }

    #[test]
    fn private_volume_and_network_opt_in() {
        let a = Path::new("launcher,root");
        let plan = plan(1, 480, 8);
        for net in [true, false] {
            let extra: &[&str] = if net {
                &["--network", "--smoke"]
            } else {
                &["--sim=off", "--battery=none"]
            };
            let o = parse(plan, &flags(extra)).unwrap();
            let cmd = command(a, a, a, plan, o);
            let args = cmd
                .get_args()
                .map(|s| s.to_str().unwrap())
                .collect::<Vec<_>>();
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
    fn smoke_requires_enabled_devices_and_no_fault() {
        let opt = parse(plan(1, 512, 32), &flags(&["--smoke", "--network"])).unwrap();
        let mut log = String::from(
            "Orbita Phone ARM64 EL1\nWFI=true\nabs=true\nabs=false\nARM64 virtio-rng online=true\nARM64 OrbitaFS restored=0 failed=0\nARM64 first frame 480x1040\nflushed=true\n",
        );
        assert!(!markers(&log, opt).unwrap());
        log.push_str("ARM64 DHCP bound\n");
        assert!(!markers(&log, opt).unwrap());
        log.push_str("ARM64 modem response\n");
        assert!(markers(&log, opt).unwrap());
        assert!(markers(&format!("{log}ARM64 fault"), opt).is_err());
        assert!(markers(&format!("{log}{log}"), opt).is_err());
    }
}
