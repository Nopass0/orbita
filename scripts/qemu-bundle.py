#!/usr/bin/env python3
"""Run a packaged x86-64 Orbita build with QEMU and OVMF, without Rust.

Copy this script as run.py alongside orbita_camera.py, camera.mjpg,
orbita_devices.py, orbita_disk.py, orbita_port.py, orbita_sensors.py, desktop/, phone/, server/ and orbita-pkg.img.
By default all writable drives live in a temporary directory. --save retains a
separate 64 MiB OrbitaFS disk for each profile in the extracted bundle.
"""
import argparse
from contextlib import ExitStack, contextmanager
import os
import platform
from pathlib import Path
from orbita_disk import create as create_orbitafs
import orbita_devices
import orbita_camera
import orbita_sensors
import shutil
import subprocess
import sys
import tempfile
import time


MARKERS = {
    "desktop": b"Orbita OS: gui first frame (software)",
    "phone": b"Orbita OS: phone scanout=480x1040 presented",
    "server": b"Orbita OS: server ready (COM1, HTTP stopped)",
}
DISK_BYTES = 64 * 1024 * 1024


def acceleration(program, requested, network):
    """Prefer hardware only when this QEMU advertises the matching engine."""
    engine = requested
    if requested == "auto":
        engine = "tcg"
        candidate = None
        if platform.machine().casefold() in ("x86_64", "amd64"):
            if sys.platform == "win32":
                candidate = "whpx"
            elif sys.platform == "linux" and Path("/dev/kvm").exists():
                candidate = "kvm"
        if candidate:
            available = subprocess.run([program, "-accel", "help"], capture_output=True,
                                       timeout=10, check=False)
            if available.returncode == 0 and candidate.encode() in available.stdout.split():
                engine = candidate
    name = "whpx,kernel-irqchip=off" if engine == "whpx" else engine
    options = ["-accel", name]
    if engine == "tcg":
        cpu = "qemu64,+rdrand" if network else "qemu64"
    elif requested == "auto":
        # If hardware is disabled at runtime, QEMU can still select TCG.
        # -cpu host would prevent that fallback.
        options += ["-accel", "tcg"]
        cpu = "max"
    else:
        cpu = "host" if engine == "kvm" else "max"
    return options + ["-cpu", cpu]


def disk_image(directory, name):
    path = directory / (name + ".img")
    if directory.is_symlink() or path.is_symlink():
        raise ValueError("Use a dedicated directory of disk image files")
    directory.mkdir(exist_ok=True)
    if path.exists():
        if not path.is_file() or path.stat().st_size != DISK_BYTES or path.stat().st_nlink != 1:
            raise ValueError(f"Unexpected disk file {path}")
    else:
        create_orbitafs(path, DISK_BYTES >> 20)
    return path


@contextmanager
def spawn(command, work, devices, camera_source, sensors=None, controls=False):
    """Attach one shared VirtIO controller, then each enabled port."""
    with ExitStack() as stack:
        pipes = {}
        if devices.enabled or controls:
            command += orbita_devices.arguments("stdio,id=at,signal=off")
            pipes = dict(stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        if sensors:
            stack.callback(sensors.close)
            command += sensors.arguments(work, devices.enabled or controls)
        camera = None
        if camera_source is not None:
            camera = orbita_camera.Camera(camera_source)
            stack.callback(camera.close)
            command += camera.arguments(work, devices.enabled or controls or sensors is not None)
        with subprocess.Popen(command, cwd=work, **pipes) as guest:
            try:
                if sensors:
                    sensors.start(guest)
                if devices.enabled or controls:
                    devices.start(guest)
                    if controls:
                        orbita_devices.console(guest, devices, sensors)
                if camera:
                    camera.start(guest)
                yield guest
            finally:
                if guest.poll() is None:
                    guest.terminate()
                    try:
                        guest.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        guest.kill()
                        guest.wait()


def smoke(command, work, marker, resolution, devices, camera_source, sensors=None, audio=False):
    with spawn(command, work, devices, camera_source, sensors) as guest:
        end = time.monotonic() + 120
        log = work / "serial.log"
        while time.monotonic() < end:
            data = log.read_bytes() if log.exists() else b""
            if guest.poll() is not None or b"panic" in data.lower():
                raise RuntimeError(data[-1600:].decode(errors="replace"))
            ready = not devices.enabled or (
                b"device port Some(SimulatedModem)" in data and
                (devices.battery is None or b"battery Some(" in data) and
                (devices.sim == "off" or b"radio sim=" in data)
            )
            attached = camera_source is None or b"virtual camera connected=true" in data
            sampled = sensors is None or b"sensor samples available=true" in data
            output = not audio or b"audio output = AC97 PCM 48000 Hz stereo" in data
            if marker in data and ready and attached and sampled and output:
                if resolution:
                    selected = f"selected GOP mode {resolution} (orbita-mode.txt)".encode()
                    if selected not in data:
                        raise RuntimeError(f"No supported GOP mode {resolution}")
                    print(selected.decode())
                if camera_source is not None:
                    print("Guest confirmed virtual camera")
                if sensors:
                    print("Guest confirmed sensor readings")
                if audio:
                    print("Guest confirmed AC97 output")
                print(marker.decode())
                return
            time.sleep(0.3)
        raise TimeoutError("Boot marker missing after 120 seconds")


def run(args, work):
    phone = args.profile == "phone"
    devices = orbita_devices.Modem(args.battery if args.battery is not None else ("87" if phone else "none"),
                                   args.sim or ("4g" if phone else "off"), args.signal, args.ring)
    if args.profile == "server" and devices.enabled:
        raise ValueError("device simulation is available only for desktop and phone")
    sensors = orbita_sensors.Sensors(args.sensors[0]) if args.sensors else None
    root = args.bundle.resolve()
    camera_source = None
    if args.camera:
        camera_source = root / "camera.mjpg" if args.camera[0] is True else Path(args.camera[0])
    boot = work / "esp/EFI/BOOT"
    boot.mkdir(parents=True)
    shutil.copyfile(root / args.profile / "EFI/BOOT/BOOTX64.EFI", boot / "BOOTX64.EFI")
    resolution = args.resolution or ("1280x720" if args.profile == "desktop" else None)
    if resolution == "auto":
        resolution = None
    if resolution:
        (work / "esp/orbita-mode.txt").write_bytes(resolution.encode("ascii"))
    shutil.copyfile(args.code, work / "code.fd")
    shutil.copyfile(args.vars, work / "vars.fd")
    disk = disk_image(root / "state" if args.save else work, args.profile)
    # Escape commas in the one absolute QEMU option value.
    image = str(disk).replace(",", ",,")
    qemu = shutil.which(args.qemu)
    if not qemu:
        raise FileNotFoundError(f"QEMU executable missing: {args.qemu}")
    command = [
        str(Path(qemu).resolve()), "-machine", "q35", "-m", "768M", "-smp", "4", "-no-reboot",
        "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
        "-drive", "if=pflash,format=raw,file=vars.fd",
        "-drive", f"file={image},format=raw,if=none,id=system",
        "-device", "ich9-ahci,id=storage", "-device", "ide-hd,drive=system,bus=storage.0",
        "-drive", "format=raw,file=fat:rw:esp",
        "-device", "virtio-rng-pci",
        "-monitor", "none",
    ]
    options = acceleration(command[0], args.accel, not args.offline)
    command += options
    if args.offline:
        command += ["-nic", "none"]
    else:
        command += ["-netdev", "user,id=lan", "-device", "e1000,netdev=lan"]
    print("QEMU", *options, "network", "off" if args.offline else "e1000",
          "desktop GOP request" if resolution else "", resolution or "", flush=True)
    if args.profile == "server":
        command += ["-display", "none", "-vga", "none"]
    else:
        shutil.copyfile(root / "orbita-pkg.img", work / "packages.img")
        command += [
            "-drive", "file=packages.img,format=raw,if=none,id=packages",
            "-device", "ide-hd,drive=packages,bus=storage.1",
            "-device", "virtio-tablet-pci",
        ]
        if args.profile == "phone":
            command += ["-vga", "none", "-device", "virtio-vga,id=video,max_outputs=1,xres=480,yres=1040"]
        if args.smoke:
            command += ["-display", "none"]
        if args.usb_debug:
            command += [
                "-device", "qemu-xhci,id=debugusb,p2=1,p3=0",
                "-chardev", "file,id=diag,path=usb-debug.log",
                "-device", "usb-serial,bus=debugusb.0,port=1,chardev=diag,always-plugged=on",
            ]
            print(f"USB metrics during this session in {work / 'usb-debug.log'}", flush=True)
        command += orbita_devices.audio_args(args.audio, args.smoke)
    if args.smoke:
        smoke(command + ["-serial", "file:serial.log"], work, MARKERS[args.profile],
              resolution, devices, camera_source, sensors, args.audio)
    elif devices.enabled or camera_source is not None or sensors or args.devices:
        serial = "file:serial.log" if devices.enabled or args.devices else "stdio"
        with spawn(command + ["-serial", serial], work, devices, camera_source, sensors, args.devices) as guest:
            if guest.wait() != 0:
                raise RuntimeError(f"QEMU exited with status {guest.returncode}")
    else:
        subprocess.run(command + ["-serial", "stdio"], cwd=work, check=True)
    if args.usb_debug:
        metrics = work / "usb-debug.log"
        if args.smoke:
            if b"driver xhci-debug bound" not in (work / "serial.log").read_bytes():
                raise RuntimeError("guest did not bind USB controller")
            if metrics.stat().st_size:
                raise RuntimeError("guest sent metrics without an explicit opt-in")
        elif metrics.stat().st_size:
            with tempfile.NamedTemporaryFile("wb", delete=False, prefix="orbita-", suffix=".usb.log") as saved:
                with metrics.open("rb") as source:
                    saved.write(source.read(16 * 1024 * 1024))
                print(f"USB metrics saved in {saved.name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", choices=MARKERS, nargs="?", default="desktop")
    parser.add_argument("--bundle", type=Path, default=Path(__file__).resolve().parent)
    parser.add_argument("--qemu", default=os.getenv("QEMU_BIN", "qemu-system-x86_64"))
    parser.add_argument("--code", type=Path, default=os.getenv("ORBITA_VM_OVMF_CODE", "/usr/share/OVMF/OVMF_CODE_4M.fd"))
    parser.add_argument("--vars", type=Path, default=os.getenv("ORBITA_VM_OVMF_VARS", "/usr/share/OVMF/OVMF_VARS_4M.fd"))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--save", action="store_true", help="keep the profile disk in state/")
    mode.add_argument("--smoke", action="store_true", help="verify a temporary headless boot and quit")
    parser.add_argument("--usb-debug", action="store_true",
                        help="attach a phone USB diagnostics device (still disabled in guest)")
    parser.add_argument("--camera", action="append", nargs="?", const=True, metavar="FILE",
                        help="attach the bundled MJPEG camera or one selected JPEG/MJPEG/AVI")
    parser.add_argument("--sensors", action="append", nargs="?", const="portrait",
                        choices=tuple(orbita_sensors.POSES), help="attach a simulated sensor hub")
    parser.add_argument("--devices", action="store_true", help="accept local hardware controls on stdin")
    orbita_devices.audio_option(parser)
    parser.add_argument("--accel", choices=("auto", "tcg", "kvm", "whpx"), default="auto",
                        help="try KVM or WHPX with a TCG fallback, or select one accelerator")
    parser.add_argument("--offline", action="store_true", help="boot with no Ethernet device")
    parser.add_argument("--resolution", choices=["auto", "1024x768", "1280x720", "1366x768", "1600x900", "1920x1080"],
                        help="desktop GOP mode, default 1280x720, use auto for firmware mode selection")
    parser.add_argument("--battery", help="none or 0..100, add + for charging")
    parser.add_argument("--sim", choices=orbita_devices.SLOTS, help="local test modem without voice or carrier")
    parser.add_argument("--signal", type=int, default=18, help="0..31, 99 means unknown")
    parser.add_argument("--ring", help="receive a local test call from this number")
    # A bare --audio before the optional profile must not swallow its name.
    argv = sys.argv[1:]
    for i, token in enumerate(argv[:-1]):
        if token == "--audio" and argv[i + 1] in MARKERS:
            argv[i] = "--audio=auto"
    args = parser.parse_args(argv)
    if args.audio and (args.profile == "server" or len(args.audio) != 1):
        parser.error("use one --audio option on desktop or phone")
    if args.camera and (args.profile == "server" or len(args.camera) != 1 or not args.camera[0]):
        parser.error("use one --camera or --camera=FILE on phone or desktop")
    if args.sensors and (args.profile == "server" or len(args.sensors) != 1):
        parser.error("use one --sensors option on phone or desktop")
    if args.devices and (args.profile == "server" or args.smoke):
        parser.error("--devices requires an interactive phone or desktop")
    if args.usb_debug and args.profile != "phone":
        parser.error("--usb-debug is available in the phone profile")
    if args.resolution and args.profile != "desktop":
        parser.error("--resolution applies to the desktop profile")
    with tempfile.TemporaryDirectory(prefix="orbita-bundle-") as temp:
        try:
            run(args, Path(temp))
        except (ValueError, OSError, subprocess.SubprocessError) as error:
            parser.error(str(error))


if __name__ == "__main__":
    main()
