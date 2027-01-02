"""Common headless desktop test fixture. Only operates on fresh temporary disks."""
import argparse
from contextlib import ExitStack
from functools import partial
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import time

import frame_timing
from orbita_disk import create

gui = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))


def changed(a, b, area):
    x0, y0, x1, y1 = area
    count = total = 0
    for y in range(y0, y1, 2):
        for x in range(x0, x1, 2):
            i = (y * 1920 + x) * 3
            count += sum(abs(a[2][i + j] - b[2][i + j]) for j in range(3)) >= 52
            total += 1
    return count / total


def move_pointer(qmp, x, y, *, delay=0.15):
    qmp.call("input-send-event", events=[
        dict(type="abs", data=dict(axis=axis, value=round(v * 32767 / limit)))
        for axis, v, limit in (("x", x, 1920), ("y", y, 1080))
    ])
    time.sleep(delay)


def touch(qmp, x, y, *, twice=False, quick=False):
    move_pointer(qmp, x, y, delay=0.04 if quick else 0.15)
    for down in [True, False] * (2 if twice else 1):
        qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])
        if not twice and (down or not quick):
            time.sleep(0.065 if quick else 0.18)


def enable_developer(qmp, serial):
    """From a fresh GOP phone, opt in using the real developer settings."""
    qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in ("ctrl", "alt", "t")],
             **{"hold-time": 70})
    gui["wait_for_gui_cycles"](serial, 2)
    # The GOP phone is a centered 600x1024 viewport at (660,28).
    touch(qmp, 660 + 520, 28 + 195)
    gui["wait_for_gui_cycles"](serial, 2)


def actions(qmp, out, root, verifier, prefix):
    serial = root / "serial.log"
    def key(*codes):
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes], **{"hold-time": 55})
        time.sleep(0.16)

    def command(value):
        punctuation = {" ": ("spc",), ".": ("dot",), "/": ("slash",),
                       ":": ("shift", "semicolon"), ">": ("shift", "dot"), "-": ("minus",),
                       "|": ("shift", "backslash")}
        for c in value:
            key(*(("shift", c.lower()) if "A" <= c <= "Z" else punctuation.get(c, (c,))))
        time.sleep(0.3)
        key("ret")

    def capture(name, *, settle=True, timed=False):
        if settle:
            gui["wait_for_gui_cycles"](serial, 2)
        path = out / f"{prefix}-{name}.ppm"
        sample = frame_timing.screendump(qmp, path, timed=timed)
        shot = gui["read_ppm"](path)
        if shot[:2] != (1920, 1080):
            raise RuntimeError("requires 1920x1080 GOP")
        print(f"captured {name}", flush=True)
        return (shot, sample) if timed else shot

    def persisted(file, expected=None):
        # Mount a fresh read-only handle after each sync. The directory entry
        # and data may reach the virtual disk on different desktop frames.
        path = "/home/user/" + file
        until = time.monotonic() + 35
        while time.monotonic() < until:
            gui["disk_sync_count"](serial)
            result = subprocess.run([verifier, "read", root / "disk.img", path],
                                    check=False, capture_output=True, timeout=5)
            if result.returncode == 0 and (expected is None or expected == result.stdout):
                print(f"verified {file} ({len(result.stdout)} bytes)", flush=True)
                return result.stdout
            time.sleep(0.25)
        raise TimeoutError(f"{file} not persisted correctly: {result.returncode}, {result.stderr[:300]!r}")

    return key, command, capture, persisted


def arguments(description, *, require_output=True):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("--efi", type=Path, default=Path("target/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    parser.add_argument("--pkg", type=Path, default=Path("target/orbita-pkg.img"))
    parser.add_argument("--verifier", type=Path, default=Path("target/release/examples/gui_workflow_disk"))
    parser.add_argument("--out", type=Path, required=require_output)
    parser.add_argument("--cpu-accelerator", choices=("tcg", "kvm"), default="tcg")
    parser.add_argument("--qemu", default=os.getenv("QEMU_BIN", "qemu-system-x86_64"))
    parser.add_argument("--code", type=Path, default=os.getenv("ORBITA_VM_OVMF_CODE", "/usr/share/OVMF/OVMF_CODE_4M.fd"))
    parser.add_argument("--vars", type=Path, default=os.getenv("ORBITA_VM_OVMF_VARS", "/usr/share/OVMF/OVMF_VARS_4M.fd"))
    return parser


def cpu_args(accel):
    """Keep the original software target unless the test explicitly requests KVM."""
    if accel == "tcg":
        return ["-accel", "tcg", "-cpu", "qemu64"]
    if accel == "kvm":
        return ["-accel", "kvm", "-cpu", "host"]
    raise ValueError("unsupported CPU accelerator")


def recheck_kvm(accel, index):
    """A fresh KVM device can replace the first one between two boots."""
    if index and accel == "kvm":
        check = Path(__file__).resolve().with_name("qemu-ci-cpu.sh")
        subprocess.run(["bash", check, "kvm"], check=True)


def graphics_qemu_args(graphics, *, windows=None):
    """Return a portable QEMU graphics prefix for the requested device.

    Linux uses a shared memfd so VirGL/Venus can share host memory. The
    Windows QEMU builds used by local smoke tests do not provide the
    ``memory-backend-memfd`` QOM type, so they use the normal machine RAM
    backend and keep the same virtio-vga device and SDL scanout.
    """
    if windows is None:
        windows = os.name == "nt"
    if windows:
        return ["-machine", "q35", "-vga", "none", "-device", graphics,
                "-display", "sdl,gl=on"]
    return ["-object", "memory-backend-memfd,id=ram,size=768M,share=on",
            "-machine", "q35,memory-backend=ram", "-vga", "none",
            "-device", graphics, "-display", "sdl,gl=on"]


def run(args, exercise, *, seed=None, devices=(), network=False, graphics=None, cpus=4,
        displays=0, reboot=None, portrait=False, offline_reboot=False, tls_peer_port=None,
        desktop_mode=None, pass_fds=(), memory_mib=768, private_medium=False, usb_boot=False,
        record_usb=False, usb_tcp=False, telegram_internet=False, usb_read_proof=False,
        tool_internet=False, usb_tcp_reads=False, phone_channel=None):
    # One private, per-boot virtio console peripheral. Never combine a
    # test sensor with any network, USB, host disk or restart scenario.
    if phone_channel is not None and (not portrait or usb_boot or private_medium or reboot
                                      or devices or network or pass_fds or graphics or displays):
        raise ValueError("phone channel requires a single offline phone")
    if type(tool_internet) is not bool or type(telegram_internet) is not bool or (tool_internet and telegram_internet):
        raise ValueError("choose at most one explicit USB internet exercise")
    public = tool_internet or telegram_internet
    if usb_tcp_reads and (usb_tcp_reads is not True or usb_tcp is not True or usb_read_proof or public
                          or cpus != 2 or args.cpu_accelerator != "kvm"):
        raise ValueError("TCP read trace requires the local two-CPU USB comparison")
    if usb_read_proof and (usb_read_proof is not True or not usb_boot or usb_tcp or public or record_usb):
        raise ValueError("read proof requires one isolated offline USB boot")
    if public and (not usb_boot or record_usb or usb_tcp or os.name != "posix" or args.cpu_accelerator != "kvm"):
        raise ValueError("public client requires a dedicated unrecorded KVM USB guest")
    if usb_tcp and (not usb_boot or record_usb or os.name != "posix"):
        raise ValueError("the local Ethernet peer requires a single POSIX USB boot")
    if record_usb and not usb_boot:
        raise ValueError("screen recording requires an isolated offline USB boot")
    if usb_boot and (seed or reboot or private_medium or devices or network or pass_fds
                     or graphics or displays or portrait or desktop_mode or not callable(args.pkg)):
        raise ValueError("protected boot requires one isolated USB image")
    # A smaller single-head firmware framebuffer for test-kit guests. Other
    # scenarios keep exactly their previous 1920x1080 / 768 MiB parameters.
    if pass_fds and (reboot or os.name != "posix"):
        raise ValueError("inherited test sockets require one POSIX guest")
    inherited = {"pass_fds": tuple(pass_fds)} if pass_fds else {}
    if (type(memory_mib) is not int or not 512 <= memory_mib <= 4096
            or (desktop_mode is not None and memory_mib != 768)):
        raise ValueError("invalid or conflicting guest RAM in MiB")
    width, height, ram = 1920, 1080, memory_mib
    if desktop_mode is not None:
        if graphics or displays or portrait:
            raise ValueError("desktop_mode requires the standard desktop VGA fixture")
        width, height, ram = desktop_mode
        if not all(type(x) is int for x in desktop_mode) or not (
                640 <= width <= 4096 and 480 <= height <= 2160 and 512 <= ram <= 4096):
            raise ValueError("invalid desktop width, height or RAM in MiB")
    peer = ""
    if tls_peer_port is not None:
        if not network or type(tls_peer_port) is not int or not 1 <= tls_peer_port <= 65535:
            raise ValueError("expected a local TLS fixture port and networking")
        # The isolated phone probe accepts only this literal test identity.
        # No host listening socket or guest-controlled destination is added.
        peer = f",guestfwd=tcp:10.0.2.101:443-tcp:127.0.0.1:{tls_peer_port}"
    out = args.out.resolve()
    out.mkdir(parents=True)
    executable = shutil.which(args.qemu)
    if executable is None:
        raise FileNotFoundError("provide a QEMU binary")
    if not usb_boot and (seed or (not portrait and desktop_mode is None)) and not args.verifier.is_file():
        raise FileNotFoundError("build gui_workflow_disk")
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as links:
        root = Path(tmp)
        if phone_channel is not None:
            links.callback(phone_channel.close)
            devices = phone_channel.arguments(root, bus=False)
        boot = root / "esp/EFI/BOOT"
        if not usb_boot:
            boot.mkdir(parents=True)
            shutil.copyfile(args.efi, boot / "BOOTX64.EFI")
        if desktop_mode is not None:
            # With no EDID, the guest normally chooses a larger GOP mode.
            (root / "esp/orbita-mode.txt").write_text(f"{width}x{height}", encoding="ascii")
        # Large direct-program tests populate a disposable medium in place.
        # The callback never receives a path outside this temporary directory.
        if callable(args.pkg):
            args.pkg(root / "packages.img")
        else:
            shutil.copyfile(args.pkg, root / "packages.img")
        shutil.copyfile(args.code, root / "code.fd")
        shutil.copyfile(args.vars, root / "vars.fd")
        if callable(seed):
            seed(root / "disk.img")
        elif seed:
            subprocess.run([args.verifier.resolve(), seed, root / "disk.img"], check=True, timeout=15)
        else:
            if not usb_boot:
                create(root / "disk.img", 32)
        command = [str(Path(executable).resolve())]
        if data := os.getenv("QEMU_DATA"):
            command += ["-L", str(Path(data).resolve())]
        if portrait:
            if graphics or displays:
                raise ValueError("phone uses one dedicated scanout")
            command += ["-machine", "q35", "-vga", "none", "-device",
                        "virtio-vga,id=video,max_outputs=1,xres=480,yres=1040", "-display", "none"]
        elif displays:
            if not 1 <= displays <= 4 or graphics:
                raise ValueError("invalid display configuration")
            command += ["-machine", "q35", "-vga", "none", "-device",
                        f"virtio-vga,id=video,max_outputs={displays},xres=1280,yres=800", "-display", "dbus"]
            for head in range(displays):
                command += ["-device", f"virtio-tablet-pci,display=video,head={head},serial=orbita-panel-{head}"]
        elif graphics:
            command += graphics_qemu_args(graphics)
        else:
            command += ["-machine", "q35", "-vga", "std", "-display", "none"]
        storage = [
            "-drive", "file=disk.img,format=raw,if=none,id=orbitadisk",
            "-device", "ich9-ahci,id=orbita_ahci", "-device", "ide-hd,drive=orbitadisk,bus=orbita_ahci.0",
            # IDE disks cannot be attached as a read-only block node.
            # The disposable overlay protects the host image. The caller
            # also checks the guest device's write counters over QMP.
            "-drive", "file=packages.img,format=raw,if=none,id=pkg" + (",snapshot=on" if private_medium else ""),
            "-device", "ide-hd,drive=pkg,bus=orbita_ahci.1",
        ]
        esp = ["-drive", "format=raw,file=fat:rw:esp"]
        if usb_boot:
            esp = []
            storage = [
                "-device", "qemu-xhci,id=xhci",
                "-drive", "file=packages.img,format=raw,if=none,id=pkg,readonly=on",
                "-device", "usb-storage,id=bootusb,bus=xhci.0,port=1,drive=pkg,removable=off,bootindex=1",
                "-boot", "strict=on",
            ]
        command += [
            *cpu_args(getattr(args, "cpu_accelerator", "tcg")), "-smp", str(cpus), "-m", str(ram),
            *storage,
            "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
            "-drive", "if=pflash,format=raw,file=vars.fd", *esp,
            "-fw_cfg", f"opt/ovmf/XResolution,string={width}", "-fw_cfg", f"opt/ovmf/YResolution,string={height}",
            *([] if displays else ["-device", "virtio-tablet-pci"]), "-device", "virtio-rng-pci",
        ]
        tail = [
            *devices, "-no-reboot",
            "-monitor", "none", "-qmp", "stdio", "-serial", "file:serial.log",
        ]
        if usb_read_proof or usb_tcp_reads:
            # Numeric SCSI read commands on the single private test device.
            # This file stays in root and is never copied to the public output.
            tail += ["-trace", "enable=scsi_disk_dma_command_READ,file=usb-reads.trace"]
        if record_usb:
            # In root (the private temporary working directory). The guest
            # never sees this monitor and no TCP port or host display opens.
            tail += ["-qmp", "unix:video.qmp,server=on,wait=off"]
        for index, scenario in enumerate([exercise, reboot] if reboot else [exercise]):
            if index:
                shutil.copyfile(args.vars, root / "vars.fd")
                (root / "serial.log").write_bytes(b"")
            log = out / ("reboot.log" if index else "serial.log")
            net = (["-netdev", "user,id=net" + peer, "-device", "e1000,netdev=net"]
                   if network and not (index and offline_reboot) else ["-nic", "none"])
            if public:
                # Only explicit manual original-client tests opt into egress.
                # No host listeners, incoming forwards, other disks or recording.
                net = ["-netdev", "user,id=tg,ipv6=off", "-device", "e1000,netdev=tg"]
            if usb_tcp:
                # Arbitrary devices, user networking and inherited descriptors
                # remain forbidden. Only the local ACK fixture owns this link.
                from desktop_tcp_peer import isolated
                fd, totals = links.enter_context(isolated(clock=time.monotonic_ns))
                net = ["-netdev", f"socket,id=link,fd={fd}", "-device", "e1000,netdev=link"]
                inherited = {"pass_fds": (fd,)}
                scenario = partial(scenario, counters=totals)
            recheck_kvm(getattr(args, "cpu_accelerator", "tcg"), index)
            with subprocess.Popen([*command, *net, *tail], cwd=root, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, **inherited) as vm:
                try:
                    if phone_channel is not None:
                        phone_channel.start(vm)
                    qmp = gui["Qmp"](vm.stdout, vm.stdin)
                    try:
                        scenario(qmp, out, root, args.verifier.resolve())
                    except Exception:
                        if vm.poll() is None and not graphics:
                            qmp.call("screendump", filename=str(out / "failure.ppm"))
                        raise
                finally:
                    if vm.poll() is None:
                        vm.kill()
                    vm.wait(timeout=10)
                    if (root / "serial.log").exists():
                        shutil.copyfile(root / "serial.log", log)
