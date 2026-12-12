#!/usr/bin/env python3
"""Verify configured roles in two isolated guests without claiming application TCP."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import runpy
import socket
import subprocess
import time

from vm_icmp_evidence import ethernet_packets, fixture_exchange
from vm_qmp import VmQmp

ROLES = {"server": (1, "52:54:00:77:00:01"), "client": (2, "52:54:00:77:00:02")}
GUI = "Orbita OS: gui first frame (software)"

NO_GOP = "Orbita OS: GOP unavailable"
HEADLESS = "Orbita OS: headless runtime ready (no framebuffer)"
ENTRY = "Orbita OS: UEFI entry reached"
MAX_SERIAL = 1024 * 1024
MAX_PACKAGE = 16 * 1024 * 1024
RING3_GUARD = "ring3: fault-kill ok=true (kernel alive)"
HELLO = "[app] signed filesystem count smoke passed"
HELLO_EXIT = "Orbita OS: autorun3 hello exit=0 ring3"


def serial_snapshot(serial):
    """Read at most one MiB of exact bytes, preserving partial final lines."""
    try:
        with serial.open("rb") as stream:
            raw = stream.read(MAX_SERIAL + 1)
    except FileNotFoundError:
        return b""
    if len(raw) > MAX_SERIAL:
        raise ValueError("guest serial log exceeds limit")
    return raw


def boot_role_ready(raw, role, mac, isolated, headless, require_package=False, forbid_fixture=False):
    """Validate fresh serial readiness without treating boot as packet exchange."""
    text = raw.decode("utf-8", errors="replace")
    lines = [line.strip() for line in text.split("\n")[:-1]]
    if any(fault in text for fault in ("Orbita OS panic", "PANIC:", "Exception Type", "!!! X64 Exception")):
        raise ValueError(f"{role}: guest fault")
    if NO_GOP in lines or lines.count(ENTRY) > 1:
        raise ValueError(f"{role}: guest lost output or rebooted")
    if headless and any(line.startswith("Orbita OS: gui ") or "framebuffer scene ready" in line for line in lines):
        raise ValueError(f"{role}: graphical output in no-GOP profile")
    if not headless and HEADLESS in lines:
        raise ValueError(f"{role}: graphical guest ran the headless profile")
    if isolated:
        marker = f"VM link role={role} ip=10.77.0.{ROLES[role][0]}/24 gateway=none dhcp=off"
        if "dhcp bound ok" in text or "dhcp discover sent" in text:
            raise ValueError(f"{role}: DHCP in isolated static profile")
    else:
        marker = "eth-e1000 10.0.2.15/24 gw=10.0.2.2 up"
        if "VM link role=" in text:
            raise ValueError(f"{role}: legacy control selected a static profile")
        if role == "invalid" and GUI in lines and "VM link ignored: Duplicate" not in text:
            raise ValueError("invalid: missing duplicate configuration refusal")
    nic = [line for line in lines if line.startswith("Orbita OS: e1000 up at ")]
    if nic and (len(nic) != 1 or f"mac={mac} " not in nic[0] or not nic[0].endswith("link=true")):
        raise ValueError(f"{role}: wrong e1000 identity or disconnected link")
    stage = HEADLESS if headless else GUI
    if ENTRY not in lines or stage not in lines or not nic or marker not in text:
        return False
    if headless and ("Orbita OS: headless profile skips UEFI GOP" not in lines
                     or "Orbita OS: boot services exited" not in lines
                     or "vfs bridge up" not in text):
        raise ValueError("headless server: incomplete no-GOP/disk boot evidence")
    if not (text.index(ENTRY) < text.index(nic[0]) < text.index(stage)
            and text.index(ENTRY) < text.index(marker) < text.index(stage)):
        raise ValueError(f"{role}: boot milestones out of order")
    if forbid_fixture and any(mark in lines for mark in (HELLO, HELLO_EXIT, "Orbita OS: autorun candidate /pkg/hello.orbpkg")):
        raise ValueError(f"{role}: server-only package appeared in the desktop guest")
    if require_package:
        if role != "server" or not headless or not isolated:
            raise ValueError("package proof is only available for the isolated headless server")
        # The legacy ring-0 autorun may print the same fixture message.
        if any(lines.count(mark) != 1 for mark in (RING3_GUARD, HELLO_EXIT, HEADLESS)):
            raise ValueError("headless server: missing or duplicate ring-3 lifecycle marker")
        start, end, ready = (lines.index(mark) for mark in (RING3_GUARD, HELLO_EXIT, HEADLESS))
        if not start < end < ready or lines[start+1:end].count(HELLO) != 1:
            raise ValueError("headless server: package did not pass in ring 3 before readiness")
    return True


def sha(path):
    """Hash a finite, disposable input or firmware file."""
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def dhcp_discoveries(trace):
    """Count ordinary outgoing DHCP frames in the QEMU Ethernet PCAP."""
    count = 0
    for packet in ethernet_packets(trace):
        if len(packet) < 38 or packet[12:14] != b"\x08\x00" or packet[23] != 17:
            continue
        offset = 14 + 4 * (packet[14] & 15)
        if packet[offset:offset+4] == b"\x00\x44\x00\x43":
            count += 1
    return count


def run(args, results, roles, isolated, headless_efi=None, package_img=None):
    """Boot both static roles or one legacy configuration without sharing files."""
    deadline = time.monotonic() + 100
    guests = []
    qmp = None
    ping_enabled = isolated and getattr(args, 'icmp_link', False)
    left, right = socket.socketpair()
    with left, right:
        try:
            for i, role in enumerate(roles):
                state = results / role
                state.mkdir()
                disk = state / "original.img"
                fixture = "server-package" if package_img and role == "server" else role
                subprocess.run([args.seed, disk, fixture], check=True, timeout=10)
                fingerprint = sha(disk)
                code = args.ovmf_code
                vars_path = state / "vars.fd"
                serial = state / "serial.log"
                esp = state / "esp"
                boot = esp / "EFI" / "BOOT"
                boot.mkdir(parents=True)
                headless = headless_efi is not None and role == "server"
                shutil.copyfile(headless_efi if headless else args.efi, boot / "BOOTX64.EFI")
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
                if headless:
                    command.extend(["-vga", "none"])
                    if package_img:
                        command.extend([
                            "-drive", f"format=raw,if=none,id=serverpkg,snapshot=on,file={package_img}",
                            "-device", "ide-hd,drive=serverpkg,bus=orbita_ahci.1",
                        ])
                command.extend(["-object", f"filter-dump,id=trace,netdev=link,file={state / 'link.pcap'},maxlen=2048"])
                if args.qemu_data:
                    command.extend(["-L", args.qemu_data])
                with (state / "qemu.log").open("xb") as log:
                    is_ping_client = ping_enabled and role == "client"
                    if is_ping_client:
                        command.extend(["-qmp", "stdio"])
                    proc = subprocess.Popen(command, stdout=subprocess.PIPE if is_ping_client else log,
                                            stdin=subprocess.PIPE if is_ping_client else None, stderr=log, pass_fds=keep)
                guests.append((role, mac, proc, serial, disk, fingerprint, headless))
                if is_ping_client:
                    helper = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
                    qmp = VmQmp(proc.stdout, proc.stdin)
            ready_since = None
            while time.monotonic() < deadline:
                ready = []
                for role, mac, proc, serial, _, _, headless in guests:
                    if proc.poll() is not None:
                        raise RuntimeError(f"{role}: guest exited early")
                    ready.append(boot_role_ready(
                        serial_snapshot(serial), role, mac, isolated, headless,
                        require_package=bool(headless and package_img),
                        forbid_fixture=bool(role == "client" and package_img),
                    ))
                if all(ready):
                    ready_since = ready_since or time.monotonic()
                    if time.monotonic() - ready_since >= 3:
                        break
                time.sleep(.2)
            else:
                raise TimeoutError("guest role and GUI milestones did not arrive")
            if ping_enabled:
                assert qmp is not None
                def send(*keys, hold=80):
                    qmp.call("send-key", keys=[{"type":"qcode","data":k} for k in keys], **{"hold-time":hold})
                    time.sleep(.14)
                send("ctrl", "alt", "t")
                client_serial = results / "client" / "serial.log"
                helper["wait_for_gui_cycles"](client_serial, count=1, timeout=15)
                helper["type_console_text"]("ping 10.77.0.1", send)
                send("ret")
                echo_deadline = time.monotonic() + 15
                while time.monotonic() < echo_deadline:
                    try:
                        complete = all(fixture_exchange(results / name / "link.pcap") for name in ("server", "client"))
                    except ValueError:
                        # QEMU may be in the middle of writing a PCAP record.
                        complete = False
                    if complete:
                        break
                    if any(g[2].poll() is not None for g in guests):
                        raise RuntimeError("isolated guest exited during ICMP check")
                    time.sleep(.3)
        finally:
            for _, _, proc, _, _, _, _ in guests:
                if proc.poll() is None:
                    proc.terminate()
            for _, _, proc, _, _, _, _ in guests:
                try:
                    proc.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)
                finally:
                    # QMP stdio belongs to this harness, not to the guest object.
                    for stream in (proc.stdin, proc.stdout):
                        if stream is not None:
                            stream.close()
        evidence = {}
        for role, mac, _, serial, disk, expected, headless in guests:
            raw = serial_snapshot(serial)
            if not boot_role_ready(raw, role, mac, isolated, headless,
                                   require_package=bool(headless and package_img),
                                   forbid_fixture=bool(role == "client" and package_img)):
                raise RuntimeError(f"{role}: final log is incomplete")
            if sha(disk) != expected:
                raise RuntimeError(f"{role}: protected input disk changed")
            count = dhcp_discoveries(results / role / "link.pcap")
            if not (count == 0 if isolated else count > 0):
                raise ValueError(f"{role}: DHCP frames={count}")
            evidence[role] = {
                "profile": "headless-no-vga" if headless else "software-gop",
                "mac": mac,
                "ip": f"10.77.0.{ROLES[role][0]}/24" if isolated else "10.0.2.15/24",
                "native_hello_verified": bool(headless and package_img),
                "server_fixture_absence_verified": bool(role == "client" and package_img),
                "serial_bytes": len(raw),
                "serial_sha256": hashlib.sha256(raw).hexdigest(),
                "pcap_sha256": sha(results / role / "link.pcap"),
                "outgoing_dhcp_frames": count,
            }
            print(f"{role}: proved address and DHCP frames={count}")
        if ping_enabled:
            for role in roles:
                if not fixture_exchange(results / role / "link.pcap"):
                    raise ValueError(f"{role}: no exact ICMP request and reply in the isolated trace")
            print("verified exact ICMP round trip between the two Orbita guests")
        return evidence


def main():
    """Run an isolated guest pair and verify default and invalid controls."""
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("qemu", "efi", "ovmf-code", "ovmf-vars", "seed", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--qemu-data", type=Path)
    parser.add_argument("--headless-efi", type=Path,
                        help="opt in to a no-VGA server paired with the normal graphical client")
    parser.add_argument("--headless-packages", type=Path,
                        help="attach only a trusted pack-all fixture to the no-VGA server")
    parser.add_argument("--icmp-link", action="store_true",
                        help="send a fixed ping from the GUI client to this isolated no-GOP server")
    args = parser.parse_args()
    if args.icmp_link and not args.headless_efi:
        parser.error("--icmp-link requires --headless-efi")
    package_copy = None
    if args.headless_packages and not args.headless_efi:
        parser.error("--headless-packages requires --headless-efi")
    if "," in str(args.out.resolve()):
        parser.error("output path must not contain a comma")
    if args.headless_packages and (
        not args.headless_packages.is_file()
        or not 0 < args.headless_packages.stat().st_size <= MAX_PACKAGE
    ):
        parser.error("headless fixture must be a regular package image of at most 16 MiB")
    args.out.mkdir()
    sources = [args.efi, args.ovmf_code, args.ovmf_vars]
    if args.headless_efi:
        sources.append(args.headless_efi)
    if args.headless_packages:
        sources.append(args.headless_packages)
    initial = {path: sha(path) for path in sources}
    if args.headless_packages:
        package_copy = args.out.resolve() / "headless-package-fixture.img"
        shutil.copyfile(args.headless_packages, package_copy)
        if sha(package_copy) != initial[args.headless_packages]:
            raise RuntimeError("package fixture changed during copy")
    if args.headless_efi and initial[args.headless_efi] == initial[args.efi]:
        raise ValueError("server headless and desktop EFI inputs must be different")
    pair = run(args, args.out, ("server", "client"), isolated=True, headless_efi=args.headless_efi, package_img=package_copy)
    controls = run(args, args.out, ("default",), isolated=False)
    controls.update(run(args, args.out, ("invalid",), isolated=False))
    if package_copy and sha(package_copy) != initial[args.headless_packages]:
        raise RuntimeError("protected local package copy changed")
    if not all(sha(path) == digest for path, digest in initial.items()):
        raise RuntimeError("protected EFI, firmware or package input changed")
    report = {
        "mode": "headless-and-desktop" if args.headless_efi else "two-desktops",
        "icmp_link_verified": args.icmp_link,
        "tcp_exercised": False,
        "guest_application_exchange_verified": False,
        "efi_and_firmware_inputs_unchanged": True,
        "guests": pair,
        "controls": controls,
    }
    with (args.out / "static-boot-evidence.json").open("x", encoding="utf-8") as output:
        json.dump(report, output, indent=2)
        output.write("\n")
    print("Verified two isolated e1000 roles, default and ambiguous-role controls; no application TCP")


if __name__ == "__main__":
    main()
