#!/usr/bin/env python3
"""Verify configured roles in two guests, not headless boot or application TCP."""
import argparse
import hashlib
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import time

ROLES = {"server": (1, "52:54:00:77:00:01"), "client": (2, "52:54:00:77:00:02")}
GUI = "Orbita OS: gui first frame (software)"


def sha(path):
    """Hash a finite, disposable input or firmware file."""
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def dhcp_discoveries(trace):
    """Count ordinary outgoing DHCP frames in the QEMU Ethernet PCAP."""
    data = trace.read_bytes()
    assert 24 <= len(data) < 1048576
    magic = data[:4]
    assert magic in (b"\xd4\xc3\xb2\xa1", b"\xa1\xb2\xc3\xd4"), magic.hex()
    endian = "<" if magic[0] == 212 else ">"
    assert struct.unpack_from(endian + "I", data, 20)[0] == 1
    pos, count = 24, 0
    while pos < len(data):
        assert pos + 16 <= len(data)
        length = struct.unpack_from(endian + "I", data, pos + 8)[0]
        pos += 16
        assert length <= 2048 and pos + length <= len(data)
        packet = data[pos:pos+length]
        pos += length
        if len(packet) < 38 or packet[12:14] != b"\x08\x00" or packet[23] != 17:
            continue
        offset = 14 + 4 * (packet[14] & 15)
        if packet[offset:offset+4] == b"\x00\x44\x00\x43":
            count += 1
    return count


def run(args, results, roles, isolated):
    """Boot both static roles or one legacy configuration without sharing files."""
    deadline = time.monotonic() + 100
    guests = []
    left, right = socket.socketpair()
    with left, right:
        try:
            for i, role in enumerate(roles):
                state = results / role
                state.mkdir()
                disk = state / "original.img"
                subprocess.run([args.seed, disk, role], check=True, timeout=10)
                fingerprint = sha(disk)
                code = args.ovmf_code
                vars_path = state / "vars.fd"
                serial = state / "serial.log"
                esp = state / "esp"
                boot = esp / "EFI" / "BOOT"
                boot.mkdir(parents=True)
                shutil.copyfile(args.efi, boot / "BOOTX64.EFI")
                (esp / "startup.nsh").write_text("fs0:\\EFI\\BOOT\\BOOTX64.EFI\r\n")
                shutil.copyfile(args.ovmf_vars, vars_path)
                if isolated:
                    fd = (left, right)[i].fileno()
                    net = f"socket,id=link,fd={fd}"
                    mac = ROLES[role][1]
                    keep = (fd,)
                else:
                    net = "user,id=link,restrict=on"
                    mac = "52:54:00:77:00:03"
                    keep = ()
                command = [args.qemu, "-machine", "q35", "-accel", "tcg", "-m", "512", "-smp", "1",
                           "-display", "none", "-no-reboot", "-monitor", "none", "-serial", f"file:{serial}",
                           "-drive", f"if=pflash,format=raw,readonly=on,file={code}",
                           "-drive", f"if=pflash,format=raw,file={vars_path}",
                           "-drive", f"format=raw,file=fat:rw:{esp}",
                           "-drive", f"format=raw,if=none,id=disk,snapshot=on,file={disk}",
                           "-device", "ich9-ahci,id=orbita_ahci",
                           "-device", "ide-hd,drive=disk,bus=orbita_ahci.0",
                           "-netdev", net, "-device", f"e1000,netdev=link,mac={mac}"]
                command.extend(["-object", f"filter-dump,id=trace,netdev=link,file={state / 'link.pcap'},maxlen=2048"])
                if args.qemu_data:
                    command.extend(["-L", args.qemu_data])
                with (state / "qemu.log").open("xb") as log:
                    proc = subprocess.Popen(command, stdout=log, stderr=log, pass_fds=keep)
                guests.append((role, mac, proc, serial, disk, fingerprint))
            ready_since = None
            while time.monotonic() < deadline:
                ready = []
                for role, mac, proc, serial, _, _ in guests:
                    assert proc.poll() is None, f"{role}: guest exited early"
                    raw = serial.read_text(errors="replace") if serial.exists() else ""
                    assert len(raw) < 1000000 and "Orbita OS panic" not in raw, f"{role}: bad guest log"
                    if isolated:
                        marker = f"VM link role={role} ip=10.77.0.{ROLES[role][0]}/24 gateway=none dhcp=off"
                        assert "dhcp bound ok" not in raw and "dhcp discover sent" not in raw, role
                    else:
                        marker = "eth-e1000 10.0.2.15/24 gw=10.0.2.2 up"
                        assert "VM link role=" not in raw, role
                        if role == "invalid":
                            assert "VM link ignored: Duplicate" in raw or GUI not in raw, role
                    ready.append(marker in raw and GUI in raw and f"mac={mac} " in raw)
                if all(ready):
                    ready_since = ready_since or time.monotonic()
                    if time.monotonic() - ready_since >= 3:
                        break
                time.sleep(.2)
            else:
                raise TimeoutError("guest role and GUI milestones did not arrive")
        finally:
            for _, _, proc, _, _, _ in guests:
                if proc.poll() is None:
                    proc.terminate()
            for _, _, proc, _, _, _ in guests:
                try:
                    proc.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)
        for role, _, _, _, disk, expected in guests:
            assert sha(disk) == expected, f"{role}: protected input disk changed"
            count = dhcp_discoveries(results / role / "link.pcap")
            assert (count == 0 if isolated else count > 0), f"{role}: DHCP frames={count}"
            print(f"{role}: proved address and DHCP frames={count}")


def main():
    """Run an isolated guest pair and verify default and invalid controls."""
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("qemu", "efi", "ovmf-code", "ovmf-vars", "seed", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--qemu-data", type=Path)
    args = parser.parse_args()
    args.out.mkdir()
    initial = {key: sha(getattr(args, key)) for key in ("efi", "ovmf_code", "ovmf_vars")}
    run(args, args.out, ("server", "client"), isolated=True)
    run(args, args.out, ("default",), isolated=False)
    run(args, args.out, ("invalid",), isolated=False)
    assert all(sha(getattr(args, key)) == value for key, value in initial.items())
    print("Verified two isolated e1000 roles, default and ambiguous-role controls")


if __name__ == "__main__":
    main()
