"""Windows WHPX smoke for upstream std or the mixed C/C++ image."""
import argparse
from contextlib import ExitStack
from pathlib import Path
from orbita_disk import create as create_orbitafs
import os
import runpy
import shutil
import socket
import subprocess
import sys
import tempfile
import select
import time

HERE = Path(__file__).resolve().parent
TARGET = HERE.parent / "target"
VERIFY = runpy.run_path(str(HERE / "check-upstream-std.py"))["verify"]


def echo(server):
    with server.accept()[0] as client:
        client.settimeout(5)
        data = bytearray()
        while len(data) < len(b"orbita-net"):
            part = client.recv(64)
            if not part:
                return
            data.extend(part)
        client.sendall(data)


def stop(process):
    if process.poll() is None:
        process.terminate()
    process.wait(timeout=5)


def verify_mixed(text):
    if not any("e1000 irq gsi=" in line and "ready=true" in line for line in text.splitlines()):
        raise ValueError("missing e1000 IRQ and received ARP reply")
    if text.count("posix sockets: delayed UDP reply received") != 2:
        raise ValueError("missing delayed UDP reply in C/C++")
    if "socket wait: e1000 RX IRQ" not in text:
        raise ValueError("no blocked syscall woke on RX interrupt")
    checks = runpy.run_path(str(HERE / "check-c-port-smoke.py"))
    for suite in ("GUEST_MARKERS", "CPP_MARKERS"):
        checks["check_serial"](text, checks[suite])
    if text.count("posix sockets: blocking read, EAGAIN, MSG_OOB and MSG_WAITALL+PEEK passed") != 2:
        raise ValueError("expected both C and C++ ring-3 socket probes")


def run(mixed=False):
    if sys.platform != "win32":
        raise RuntimeError("This smoke requires Windows Hypervisor Platform")
    qemu = os.environ.get("QEMU_BIN") or shutil.which("qemu-system-x86_64") or (
        Path(os.environ["ProgramFiles"]) / "qemu/qemu-system-x86_64.exe")
    firmware = TARGET / "qemu-firmware"
    profile = "mixed" if mixed else "std"
    work = Path(tempfile.mkdtemp(dir=TARGET, prefix=f"{profile}-whpx-"))
    print(f"Proof directory: {work}", flush=True)
    boot = work / "esp/EFI/BOOT"
    boot.mkdir(parents=True)
    shutil.copyfile(TARGET / "x86_64-orbita-uefi/release/orbita-kernel.efi", boot / "BOOTX64.EFI")
    shutil.copyfile(firmware / "edk2-vars.fd", work / "vars.fd")
    shutil.copyfile(firmware / "edk2-x86_64-code.fd", work / "code.fd")
    shutil.copyfile(TARGET / f"orbita-{profile}-smoke-pkg.img", work / "packages.img")
    create_orbitafs(work / "disk.img", 32)
    command = [
        qemu, "-machine", "q35", "-accel", "whpx,kernel-irqchip=off",
        "-m", "512", "-smp", "2", "-display", "none", "-no-reboot",
        "-serial", "file:serial.log", "-monitor", "stdio",
        "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
        "-drive", "if=pflash,format=raw,file=vars.fd",
        "-drive", "format=raw,file=fat:rw:esp",
        "-drive", "if=none,id=d,format=raw,file=disk.img",
        "-device", "ich9-ahci,id=a", "-device", "ide-hd,drive=d,bus=a.0",
        "-drive", "if=none,id=k,format=raw,file=packages.img",
        "-device", "ide-hd,drive=k,bus=a.1",
        "-netdev", "user,id=n", "-device", "e1000,netdev=n",
    ]
    log = work / "serial.log"
    ready = work / "dns.ready"
    with ExitStack() as cleanup:
        if mixed:
            udp = cleanup.enter_context(socket.socket(socket.AF_INET, socket.SOCK_DGRAM))
            udp.bind(("127.0.0.1", 47322))
        if not mixed:
            server = cleanup.enter_context(socket.socket())
            server.bind(("127.0.0.1", 47321))
            server.listen(1)
            echoed = False
            dns = subprocess.Popen([sys.executable, HERE / "orbita-test-dns.py", "5399", ready])
            cleanup.callback(stop, dns)
            deadline = time.monotonic() + 5
            while not ready.exists():
                if dns.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError("local DNS fixture did not start")
                time.sleep(.05)
        guest = subprocess.Popen(command, cwd=work, stdin=subprocess.PIPE,
                                 stdout=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW)
        cleanup.callback(guest.stdin.close)
        cleanup.callback(stop, guest)
        sent = False
        deadline = time.monotonic() + 110
        while time.monotonic() < deadline:
            if guest.poll() is not None:
                raise RuntimeError(f"WHPX guest stopped, code {guest.returncode}")
            if mixed and select.select([udp], [], [], 0)[0]:
                data, peer = udp.recvfrom(64)
                if data == b"orbita-rx":
                    time.sleep(.15)
                    udp.sendto(b"irq-awake", peer)
            if not mixed and not echoed and select.select([server], [], [], 0)[0]:
                echo(server)
                echoed = True
            text = log.read_text(errors="replace") if log.exists() else ""
            if not mixed and not sent and "argv and environment from PROCESS_START passed" in text:
                for key in "abc":
                    guest.stdin.write(f"sendkey {key} 30\n".encode())
                    guest.stdin.flush()
                    time.sleep(.08)
                sent = True
            if "gui first frame" in text:
                if mixed:
                    verify_mixed(text)
                    print("Orbita mixed hardware-accelerated smoke passed")
                    return
                VERIFY(text)
                if "console input received" not in text:
                    raise RuntimeError("missing injected input")
                print("Orbita std hardware-accelerated smoke passed")
                return
            time.sleep(.05)
        raise RuntimeError("no first frame within 110 seconds")


if __name__ == "__main__":
    try:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--mixed", action="store_true", help="run C and C++ probes")
        run(parser.parse_args().mixed)
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as exc:
        sys.exit(str(exc))
