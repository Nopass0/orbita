#!/usr/bin/env python3
"""Boot two isolated QEMU guests and verify one native Rust std TCP exchange."""
import argparse
import hashlib
from pathlib import Path
import shutil
import socket
import subprocess
import time
from vm_icmp_evidence import ethernet_packets, wire_checksum_valid

parser = argparse.ArgumentParser(description=__doc__)
for option in ("qemu", "ovmf-code", "ovmf-vars", "efi", "headless-efi",
               "seed", "server-packages", "client-packages", "out"):
    parser.add_argument("--" + option, required=True, type=Path)
parser.add_argument("--qemu-data", type=Path)
args = parser.parse_args()
if not __debug__:
    parser.error("the proof requires enabled Python assertions")
for name in ("qemu", "ovmf_code", "ovmf_vars", "efi", "headless_efi", "seed", "server_packages", "client_packages"):
    try:
        f = getattr(args, name).resolve(strict=True)
    except (OSError, RuntimeError) as error:
        parser.error(f"{name}: {error}")
    if not f.is_file() or f.stat().st_size == 0 or any(x in str(f) for x in (",", "\r", "\n")):
        parser.error(f"{name}: expected a regular nonempty file with no comma or newline in its path")
    setattr(args, name, f)
for f in (args.server_packages, args.client_packages):
    if f.stat().st_size > 16 * 1024 * 1024:
        parser.error("package image exceeds the fixture bound")
if args.server_packages == args.client_packages or args.efi == args.headless_efi:
    parser.error("use separate packages and EFIs for the two roles")
out = args.out.resolve()
if any(x in str(out) for x in (",", "\r", "\n")):
    parser.error("output path may not contain a comma or newline")
out.mkdir()
code, var = args.ovmf_code, args.ovmf_vars
roles = ("server", "client")
jobs = {}
files = {code, var}

def sha(p):
    with p.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()

def prepare(role):
    p = out / role
    (p / "esp/EFI/BOOT").mkdir(parents=True)
    disk = p / "disk.img"
    subprocess.run([args.seed, disk, f"{role}-package"], check=True, timeout=10)
    efi = args.headless_efi if role == "server" else args.efi
    dest = p / "esp/EFI/BOOT/BOOTX64.EFI"
    shutil.copyfile(efi, dest)
    v = p / "vars.fd"
    shutil.copyfile(var, v)
    (p / "esp/startup.nsh").write_bytes(b"fs0:\\EFI\\BOOT\\BOOTX64.EFI\r\n")
    pkg = args.server_packages if role == "server" else args.client_packages
    files.update((efi, dest, disk, pkg))
    return p, disk, v, pkg

def launch(pair, i, role, setup):
    p, disk, v, pkg = setup
    mac = f"52:54:00:77:00:0{i+1}"
    fd = pair[i].fileno()
    command = [args.qemu, "-machine", "q35", "-accel", "tcg", "-m", "512", "-smp", "1",
            "-display", "none", "-no-reboot", "-monitor", "none", "-serial", f"file:{p/'serial.log'}",
            "-drive", f"if=pflash,format=raw,readonly=on,file={code}",
            "-drive", f"if=pflash,format=raw,file={v}",
            "-drive", f"format=raw,file=fat:rw:{p/'esp'}",
            "-drive", f"if=none,id=disk,format=raw,snapshot=on,file={disk}",
            "-drive", f"if=none,id=pkg,format=raw,snapshot=on,file={pkg}",
            "-device", "ich9-ahci,id=orbita_ahci",
            "-device", "ide-hd,drive=disk,bus=orbita_ahci.0",
            "-device", "ide-hd,drive=pkg,bus=orbita_ahci.1",
            "-netdev", f"socket,id=link,fd={fd}", "-device", f"e1000,netdev=link,mac={mac}",
            "-object", f"filter-dump,id=trace,netdev=link,file={p/'link.pcap'},maxlen=2048"]
    if role == "server":
        command.extend(("-vga", "none"))
    if args.qemu_data:
        command.extend(("-L", args.qemu_data.resolve(strict=True)))
    with (p/"qemu.log").open("xb") as log:
        jobs[role] = subprocess.Popen(command, stdout=log, stderr=log, stdin=subprocess.DEVNULL, pass_fds=(fd,))

def lines(role):
    f = out / role / "serial.log"
    if not f.exists():
        return []
    with f.open("rb") as s:
        raw = s.read(1024 * 1024 + 1)
    assert len(raw) <= 1024 * 1024
    return [line.strip() for line in raw.decode("utf-8", "replace").split("\n")[:-1]]

def wait(stage, role, markers, max_sec=95):
    t = time.monotonic() + max_sec
    while time.monotonic() < t:
        for r, process in jobs.items():
            if process.poll() is not None:
                raise RuntimeError(f"{r} exited early: {process.returncode}")
        host = lines(role)
        if any(any(fault in l for fault in ("Orbita OS panic", "PANIC:", "Exception Type", "!!! X64 Exception", f"autorun3 vm-tcp-{role} failed:")) for l in host):
            raise RuntimeError(f"{role} fault or native launcher failure at {stage}")
        if any(l.startswith(f"Orbita OS: autorun3 vm-tcp-{role} exit=") and " exit=0 ring3" not in l for l in host):
            raise RuntimeError(f"{role}: native process returned nonzero at {stage}")
        idx = [host.index(m) for m in markers if m in host]
        if len(idx) == len(markers) and idx == sorted(set(idx)):
            print(stage, flush=True)
            return
        time.sleep(.12)
    raise TimeoutError(stage)

def payloads(path):
    server, client = (bytes((10,77,0,n)) for n in (1,2))
    expected = [(client, server, b"orbita-vm\0request\n"), (server, client, b"orbita-vm\0reply\n")]
    result = []
    for p in ethernet_packets(path):
        if len(p) < 54 or p[12:14] != b"\x08\x00" or p[14]>>4 != 4 or p[23] != 6:
            continue
        source, target = p[26:30], p[30:34]
        if (source, target) not in ((server, client), (client, server)):
            continue
        h = (p[14] & 15) * 4
        end = 14 + int.from_bytes(p[16:18], "big")
        seg = p[14+h:end]
        assert h >= 20 and end <= len(p) and len(seg) >= 20
        assert not int.from_bytes(p[20:22], "big") & 0xbfff
        assert wire_checksum_valid(p[14:14+h])
        assert wire_checksum_valid(source + target + b"\0\x06" + len(seg).to_bytes(2,"big") + seg)
        assert int.from_bytes(seg[:2] if source == server else seg[2:4], "big") == 47411
        macs = bytes.fromhex("525400770001525400770002" if target == server else "525400770002525400770001")
        assert p[:12] == macs
        offset = (seg[12]>>4)*4
        assert 20 <= offset <= len(seg)
        if msg := seg[offset:]:
            result.append((source,target,msg))
    assert result == expected, result

setup = [prepare(role) for role in roles]
initial = {f: sha(f) for f in files}
try:
    pair = socket.socketpair()
    with pair[0], pair[1]:
        launch(pair, 0, "server", setup[0])
        wait("SERVER_READY", "server", ["Orbita OS: VM link role=server ip=10.77.0.1/24 gateway=none dhcp=off",
             "[app] orbita-vm tcp: server ready 10.77.0.1:47411"])
        launch(pair, 1, "client", setup[1])
        wait("CLIENT_EXIT0_FRAME", "client", ["Orbita OS: VM link role=client ip=10.77.0.2/24 gateway=none dhcp=off",
             "[app] orbita-vm tcp: client exact reply from 10.77.0.1:47411", "Orbita OS: autorun3 vm-tcp-client exit=0 ring3",
             "Orbita OS: gui first frame (software)"])
        wait("SERVER_EXIT0_HEADLESS", "server", ["[app] orbita-vm tcp: server exact request and reply",
             "Orbita OS: autorun3 vm-tcp-server exit=0 ring3", "Orbita OS: headless runtime ready (no framebuffer)"])
finally:
    for proc in jobs.values():
        if proc.poll() is None:
            proc.terminate()
    for proc in jobs.values():
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
    for f, result in initial.items():
        assert sha(f) == result, f
for role in roles:
    serial = lines(role)
    other = "client" if role == "server" else "server"
    assert not any(f"vm-tcp-{other}" in l or "dhcp bound ok" in l or "dhcp discover sent" in l for l in serial)
    assert serial.count(f"Orbita OS: autorun3 vm-tcp-{role} exit=0 ring3") == 1
    payloads(out / role / "link.pcap")
print("VM_QEMU_NATIVE_TCP_EXACT_PASS")
