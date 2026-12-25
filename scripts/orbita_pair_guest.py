"""Owned QEMU session, one disk and one set of virtual devices per slot."""
from contextlib import ExitStack, suppress
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile

if __package__:
    from . import orbita_arm as arm, orbita_camera as camera, orbita_devices as radio
    from . import orbita_nearby as link, orbita_pair_qmp as monitor, orbita_sensors as sensors
    from .orbita_pair_profile import ROOT, MIB, check_disk, regular
    from .orbita_port import Channel
else:
    import orbita_arm as arm
    import orbita_camera as camera
    import orbita_devices as radio
    import orbita_nearby as link
    import orbita_pair_qmp as monitor
    import orbita_sensors as sensors
    from orbita_pair_profile import ROOT, MIB, check_disk, regular
    from orbita_port import Channel


class Modem(Channel):
    def __init__(self, profile):
        super().__init__("modem", "at", 1, radio.NAME)
        self.radio = radio.Modem(profile.battery, profile.sim, profile.signal)

    def serve(self, port):
        self.radio.serve(port, port)


def firmware():
    code, data = os.getenv("ORBITA_VM_OVMF_CODE"), os.getenv("ORBITA_VM_OVMF_VARS")
    if code or data:
        if not (code and data):
            raise ValueError("Set both ORBITA_VM_OVMF_CODE and ORBITA_VM_OVMF_VARS")
        return Path(code), Path(data)
    for folder in (ROOT / "target/qemu-firmware", ROOT / "firmware", Path("/usr/share/OVMF")):
        for names in (("edk2-x86_64-code.fd", "edk2-vars.fd"),
                      ("edk2-x86_64-code.fd", "edk2-i386-vars.fd"),
                      ("OVMF_CODE_4M.fd", "OVMF_VARS_4M.fd")):
            a, b = (folder / name for name in names)
            if a.is_file() and b.is_file():
                return a, b
    raise ValueError("Set ORBITA_VM_OVMF_CODE and ORBITA_VM_OVMF_VARS for x86-64")


def stage(source, target, limit, *, header=b""):
    if not source.is_file() or not 0 < source.stat().st_size <= limit:
        raise ValueError(f"Missing or invalid VM image: {source}")
    with source.open("rb") as reader:
        if header and reader.read(len(header)) != header:
            raise ValueError(f"Wrong VM image format: {source}")
        reader.seek(0)
        with target.open("xb") as writer:
            left = limit
            while chunk := reader.read(min(256 * 1024, left + 1)):
                if len(chunk) > left:
                    raise ValueError("VM image grew past its budget")
                writer.write(chunk)
                left -= len(chunk)


def x86(profile, work):
    executable = shutil.which(os.getenv("QEMU_BIN", "qemu-system-x86_64"))
    if not executable:
        raise FileNotFoundError("Set QEMU_BIN for x86-64")
    code, data = firmware()
    stage(code, work / "code.fd", 32 * MIB)
    stage(data, work / "vars.fd", 32 * MIB)
    boot = work / "esp/EFI/BOOT"
    boot.mkdir(mode=0o700, parents=True)
    stage(Path(profile.image), boot / "BOOTX64.EFI", 128 * MIB, header=b"MZ")
    phone = profile.kind == "phone"
    command = [
        str(Path(executable).resolve()), "-machine", "q35", "-accel", "tcg", "-cpu", "qemu64",
        "-m", str(profile.ram_mib), "-smp", str(profile.cpus),
        "-serial", "file:../serial.log", "-monitor", "none", "-no-reboot",
        "-device", "virtio-rng-pci", "-device", "virtio-tablet-pci",
        "-vga", "none" if phone else "std",
        "-drive", "file=../disk.img,format=raw,if=none,id=guestdisk",
        "-device", "ich9-ahci,id=orbita_ahci",
        "-device", "ide-hd,drive=guestdisk,bus=orbita_ahci.0",
        "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
        "-drive", "if=pflash,format=raw,file=vars.fd",
        "-drive", "format=raw,file=fat:rw:esp",
    ]
    packages = Path(os.getenv("ORBITA_PAIR_PACKAGES", str(ROOT / "target/orbita-pkg.img")))
    if packages.is_file():
        stage(packages, work / "packages.img", 512 * MIB)
        command.extend(["-drive", "file=packages.img,format=raw,if=none,id=packages",
                        "-device", "ide-hd,drive=packages,bus=orbita_ahci.1"])
    if phone:
        command.extend(["-device", "virtio-vga,id=video,max_outputs=1,xres=480,yres=1040"])
    return command


def launch_command(root, slot, profile, work, endpoints, headless):
    disk = check_disk(root / slot, profile)
    aarch64 = profile.kind == "arm64"
    if aarch64:
        binary = os.getenv("QEMU_ARM_BIN", "qemu-system-aarch64")
        command = arm.machine(binary, profile.ram_mib, Path(profile.image), disk, profile.cpus)
        command[command.index("file:serial.log")] = "file:../serial.log"
    else:
        command = x86(profile, work)
    if "QEMU_DATA" in os.environ:
        command.extend(["-L", str(Path(os.environ["QEMU_DATA"]).absolute())])
    if headless:
        command.extend(["-display", "none"])
    command.extend(["-name", f"Orbita {slot.upper()} - {profile.kind}", "-nic", "none",
                    "-qmp", "unix:../qmp.sock,server=on,wait=off"])
    transport = "device" if aarch64 else "pci"
    command.extend(["-device", f"virtio-serial-{transport},id=handset,max_ports=5"])
    for endpoint in endpoints:
        command.extend(endpoint.arguments(work, True))
    command.extend(link.devices(root / "run", slot, arm=aarch64, bus="handset", reconnect=True))
    return command


def rotate(path):
    """Never truncate an existing user file or follow a link as a log."""
    if os.path.lexists(path):
        regular(path)
        for number in range(1, 1001):
            target = path.with_name(f"{path.stem}-{number}.log")
            if not os.path.lexists(target):
                path.rename(target)
                return
        raise ValueError("Archive old guest logs before starting more sessions")


class Guest:
    def __init__(self, root, slot, profile, headless):
        self.folder = root / slot
        self.slot = slot
        self.profile = profile
        self.headless = headless
        self.owner = None
        self.process = None
        self.channels = []
        self.modem = None
        self.sensors = None
        self.exit_code = None
        self.ready = False
        self.nearby = False
        self.markers = (b"ARM64 first frame 480x1040" if profile.kind == "arm64"
                        else b"Orbita OS: phone scanout=480x1040 presented"
                        if profile.kind == "phone" else b"Orbita OS: gui first frame")
        self.log_offset = 0
        self.previous = b""

    def boot(self):
        if self.active():
            raise ValueError("Guest already running")
        self.stop()
        check_disk(self.folder, self.profile)
        if os.path.lexists(self.folder / "qmp.sock"):
            raise ValueError("QMP socket occupied, check for another guest")
        self.owner = ExitStack()
        try:
            temporary = tempfile.TemporaryDirectory(prefix="vm-", dir=self.folder)
            work = Path(self.owner.enter_context(temporary))
            self.modem = Modem(self.profile)
            self.sensors = sensors.Sensors(self.profile.sensors)
            self.channels = [self.modem, self.sensors]
            if self.profile.camera:
                self.channels.append(camera.Camera(arm.camera_source([True])))
            for endpoint in self.channels:
                self.owner.callback(endpoint.close)
            args = launch_command(self.folder.parent, self.slot, self.profile,
                                  work, self.channels, self.headless)
            rotate(self.folder / "serial.log")
            rotate(self.folder / "qemu.log")
            self.exit_code = None
            self.ready = self.nearby = False
            self.log_offset = 0
            self.previous = b""
            log = self.owner.enter_context((self.folder / "qemu.log").open("xb"))
            env = dict(os.environ, TMPDIR=str(work), TEMP=str(work), TMP=str(work))
            self.process = subprocess.Popen(
                args, cwd=work, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                start_new_session=True, close_fds=True,
            )
            for channel in self.channels:
                channel.start(self.process)
        except BaseException:
            self.stop()
            raise

    def active(self):
        return self.process is not None and self.process.poll() is None

    def stop(self):
        if self.process is not None:
            if self.active():
                with suppress(ValueError, OSError):
                    with monitor.Monitor(self.folder, timeout=0.6) as qmp:
                        qmp.call("quit")
                try:
                    self.process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    self.process.terminate()
                    try:
                        self.process.wait(timeout=3)
                    except subprocess.TimeoutExpired:
                        self.process.kill()
            self.exit_code = self.process.wait()
            self.process = None
            path = self.folder / "qmp.sock"
            with suppress(FileNotFoundError):
                if stat.S_ISSOCK(path.lstat().st_mode):
                    path.unlink()
        if self.owner is not None:
            owner, self.owner = self.owner, None
            owner.close()
        self.channels = []

    def event(self, words):
        if not self.active() or not words:
            raise ValueError("Guest not running or event missing")
        text = " ".join(words)
        if words[0] in ("battery", "signal", "ring", "hangup", "busy", "sim"):
            accepted = self.modem.radio.control(text)
        else:
            accepted = self.sensors.update(text)
        if not accepted:
            raise ValueError("Invalid or unavailable device action")
        return {"slot": self.slot, "event": words[0], "ok": True}

    def scan(self):
        if not self.active() or self.ready and self.nearby:
            return
        path = self.folder / "serial.log"
        if not path.exists():
            return
        meta = regular(path)
        if meta.st_size > 8 * MIB or meta.st_size < self.log_offset:
            raise ValueError("Unexpected VM boot log size")
        with path.open("rb") as serial:
            serial.seek(self.log_offset)
            data = self.previous + serial.read(256 * 1024)
            self.log_offset = serial.tell()
        # Keep only enough for boot markers that span adjacent reads. Never
        # copy guest text, phone numbers, file names or payloads to status.
        self.previous = data[-80:]
        self.ready |= self.markers in data
        self.nearby |= b"nearby attached=true" in data
        if self.ready and self.nearby:
            self.previous = b""

    def status(self):
        self.scan()
        return {"kind": self.profile.kind, "running": self.active(),
                "pid": self.process.pid if self.active() else None,
                "exit": self.exit_code, "booted": self.ready, "nearby_seen": self.nearby,
                "device_errors": [c.label for c in self.channels if c.error is not None]}
