"""Opt-in Orbita two-guest TCP smoke; never substitutes a host echo listener.

Provide two independently prepared boot images. Both guests know a fresh
128-bit run challenge and have static e1000 addresses 10.77.0.1/24 (server)
and 10.77.0.2/24 (client). Their independent native apps must log the TCP
events described by markers(). The server is headless; the client presents
the desktop before starting the exchange.

The host creates an anonymous Unix socket pair and only transfers its
endpoints to QEMU. No NIC bridge, Internet adapters or host TCP listener
are present. Tooling for provisioning the guest apps is a separate step.

Use --boot-only to prove two real Orbita desktops and two configured NICs
with the same link isolation. Optional --verify-link checks ordinary DHCP
Discover frames at both virtual filters. Neither mode exercises TCP.
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import socket
import stat
import struct
import subprocess
import tempfile
import time
from pathlib import Path

SERVER_IP = "10.77.0.1"
CLIENT_IP = "10.77.0.2"
SERVER_MAC = "52:54:00:77:00:01"
CLIENT_MAC = "52:54:00:77:00:02"
BOOT = "Orbita OS: UEFI entry reached"
NO_GOP = "Orbita OS: GOP unavailable"
GUI = "Orbita OS: gui first frame (software)"
PREFIX = "ORBITA_NET_SMOKE "
STATUSES = (
    "Orbita OS: net-smoke app=server exit=0 ring3",
    "Orbita OS: net-smoke app=client exit=0 ring3",
)
HEADLESS = "Orbita OS: net-smoke headless ready"
MAX_SERIAL_BYTES = 2 * 1024 * 1024
MAX_CAPTURE_BYTES = 256 * 1024
MAX_FRAME_BYTES = 1600
CHALLENGE = re.compile(r"[0-9a-f]{32}")
MAX_GUEST_DISK_BYTES = 64 * 1024 * 1024 * 1024
MAX_VERIFIED_IMAGE_BYTES = 256 * 1024 * 1024
HASH_CHUNK_BYTES = 1024 * 1024


def markers(role, challenge):
    """Build exact serial milestones from the externally provisioned challenge."""
    peer = CLIENT_IP if role == "server" else SERVER_IP
    def msg(event):
        return f"{PREFIX}role={role} event={event}"
    packet = f" peer={peer} payload={challenge}"
    if role == "server":
        return (msg("listen") + f" address={SERVER_IP}", msg("receive") + packet,
                msg("send") + packet)
    return (msg("send") + packet, msg("receive") + packet)


def transcript_ready(raw, role, challenge):
    """Return true for a complete valid transcript; raise for inconsistent evidence."""
    if len(raw) > MAX_SERIAL_BYTES:
        raise ValueError(f"{role}: serial log exceeds limit")
    if any(fail in raw for fail in ("PANIC:", "Exception Type", "!!! X64 Exception")):
        raise ValueError(f"{role}: guest fault")
    # A serial file can end in a partial line while QEMU is writing it.
    lines = [line.strip() for line in raw.split("\n")[:-1]]
    if NO_GOP in lines:
        if role == "server":
            raise ValueError("server: kernel requires GOP; use a no-GOP-capable headless build")
        raise ValueError("client: UEFI graphics output unavailable")
    if lines.count(BOOT) > 1:
        raise ValueError(f"{role}: guest rebooted")
    observed = [(i, line) for i, line in enumerate(lines) if line.startswith(PREFIX)]
    expected = markers(role, challenge)
    if tuple(line for _, line in observed) != expected[:len(observed)]:
        raise ValueError(f"{role}: invalid application event, peer, or challenge")
    if role == "server" and any(line.startswith("Orbita OS: gui ") for line in lines):
        raise ValueError("server: unexpected GUI in headless guest")
    status = STATUSES[0 if role == "server" else 1]
    app = f"Orbita OS: net-smoke app={role} "
    exits = [(i, line) for i, line in enumerate(lines) if line.startswith(app)]
    if any(line != status for _, line in exits) or len(exits) > 1:
        raise ValueError(f"{role}: ambiguous or failed ring3 exit")
    if exits and len(observed) != len(expected):
        raise ValueError(f"{role}: exited before emitting exchange evidence")
    stage = HEADLESS if role == "server" else GUI
    if not (BOOT in lines and stage in lines and len(observed) == len(expected)
            and len(exits) == 1):
        return False
    if not (lines.index(BOOT) < lines.index(stage) < observed[0][0]
            and observed[-1][0] < exits[0][0]):
        raise ValueError(f"{role}: evidence must follow boot/profile and precede exit")
    return True


def boot_only_ready(raw, role):
    """Require one boot, the assigned e1000 MAC, and a software desktop, in order."""
    if len(raw) > MAX_SERIAL_BYTES:
        raise ValueError(f"{role}: serial log exceeds limit")
    if any(fail in raw for fail in ("PANIC:", "Exception Type", "!!! X64 Exception")):
        raise ValueError(f"{role}: guest fault")
    lines = [line.strip() for line in raw.split("\n")[:-1]]
    if NO_GOP in lines:
        raise ValueError(f"{role}: UEFI graphics output unavailable")
    if lines.count(BOOT) > 1:
        raise ValueError(f"{role}: guest rebooted")
    mac = SERVER_MAC if role == "server" else CLIENT_MAC
    nic = [(i, line) for i, line in enumerate(lines) if line.startswith("Orbita OS: e1000 up at ")]
    if len(nic) > 1 or any(f" mac={mac} " not in line for _, line in nic):
        raise ValueError(f"{role}: unexpected e1000 MAC")
    if nic and not nic[0][1].endswith(" link=true"):
        raise ValueError(f"{role}: e1000 link is down")
    if not (BOOT in lines and nic and GUI in lines):
        return False
    if not lines.index(BOOT) < nic[0][0] < lines.index(GUI):
        raise ValueError(f"{role}: boot milestones out of order")
    return True


def drive(path, options):
    # QEMU comma-separated options escape literal commas by doubling them.
    return f"file={str(path).replace(',', ',,')},{options}"


def dhcp_discover_source(frame):
    """Recognize ordinary untagged IPv4 DHCP Discover broadcasts."""
    if len(frame) < 282 or frame[:6] != b"\xff" * 6 or frame[12:14] != b"\x08\x00":
        return None
    header = (frame[14] & 15) * 4
    if frame[14] >> 4 != 4 or header < 20 or header > 60 or frame[23] != 17:
        return None
    udp = 14 + header
    if len(frame) < udp + 248 or frame[udp:udp + 4] != b"\x00D\x00C":
        return None
    length = int.from_bytes(frame[udp + 4:udp + 6], "big")
    if length < 252 or udp + length > len(frame):
        return None
    packet = frame[udp + 8:udp + length]
    if (packet[:3] != b"\x01\x01\x06" or packet[28:34] != frame[6:12]
            or packet[236:240] != b"\x63\x82\x53\x63"):
        return None
    cursor = 240
    while cursor < len(packet):
        op = packet[cursor]
        cursor += 1
        if op == 0:
            continue
        if op == 255 or cursor == len(packet):
            break
        size = packet[cursor]
        cursor += 1
        if cursor + size > len(packet):
            return None
        if op == 53:
            return frame[6:12].hex(":") if size == 1 and packet[cursor] == 1 else None
        cursor += size
    return None


def capture_dhcps(path):
    """Return DHCP Discover hashes by source MAC from a bounded QEMU PCAP snapshot."""
    try:
        with path.open("rb") as stream:
            raw = stream.read(MAX_CAPTURE_BYTES + 1)
    except FileNotFoundError:
        return {}
    if len(raw) > MAX_CAPTURE_BYTES:
        raise ValueError("link capture exceeded its evidence budget")
    if len(raw) < 24:
        return {}
    orders = {b"\xd4\xc3\xb2\xa1": "<", b"\xa1\xb2\xc3\xd4": ">"}
    order = orders.get(raw[:4])
    if order is None or struct.unpack_from(order + "I", raw, 20)[0] != 1:
        raise ValueError("link capture is not an Ethernet PCAP")
    matched = {}
    cursor = 24
    while cursor + 16 <= len(raw):
        kept, wire = struct.unpack_from(order + "II", raw, cursor + 8)
        cursor += 16
        if kept > MAX_FRAME_BYTES or kept > wire:
            raise ValueError("invalid link capture packet length")
        if cursor + kept > len(raw):
            break  # The final record can still be in flight.
        frame = raw[cursor:cursor + kept]
        cursor += kept
        if kept == wire and (source := dhcp_discover_source(frame)):
            matched.setdefault(source, set()).add(hashlib.sha256(frame).hexdigest())
    return matched


def link_evidence(captures):
    """Require identical Discover bytes from each guest at both guest-facing filters."""
    first, second = (capture_dhcps(captures[role]) for role in ("server", "client"))
    shared = {mac: sorted(first.get(mac, set()) & second.get(mac, set()))
              for mac in (SERVER_MAC, CLIENT_MAC)}
    if not all(shared.values()):
        return None
    return {mac: hashes[0] for mac, hashes in shared.items()}


def qemu_command(qemu, code, vars_image, disk, serial, role, fd, qemu_data=None, *, boot_only=False, capture=None):
    """Create a fresh Q35/TCG QEMU command with a single point-to-point e1000 NIC."""
    mac = SERVER_MAC if role == "server" else CLIENT_MAC
    command = [str(qemu), "-machine", "q35", "-accel", "tcg", "-m", "384",
               "-smp", "1", "-netdev", f"socket,id=link,fd={fd}",
               "-device", f"e1000,netdev=link,mac={mac}",
               "-drive", drive(code, "if=pflash,format=raw,readonly=on"),
               "-drive", drive(vars_image, "if=pflash,format=raw"),
               "-drive", drive(disk, "format=raw,snapshot=on"),
               "-display", "none", "-vga", "none" if role == "server" and not boot_only else "std",
               "-monitor", "none", "-serial", f"file:{serial}", "-no-reboot"]
    if capture is not None:
        filename = str(capture).replace(",", ",,")
        command += ["-object", f"filter-dump,id=linktrace,netdev=link,file={filename},maxlen={MAX_FRAME_BYTES}"]
    if qemu_data is not None:
        command += ["-L", str(qemu_data)]
    return command


def read_serial(log):
    """Read a bounded serial snapshot without depending on guest-flush timing."""
    try:
        with log.open("rb") as stream:
            return stream.read(MAX_SERIAL_BYTES + 1).decode("latin1")
    except FileNotFoundError:
        return ""


def image_identity(path, description, maximum=None):
    """Check a nonempty regular image and return its device/inode identity."""
    entry = path.lstat()
    if not stat.S_ISREG(entry.st_mode):
        raise ValueError(f"{description}: provide a regular file, not a device or link")
    if entry.st_size <= 0 or (maximum is not None and entry.st_size > maximum):
        raise ValueError(f"{description}: image size is outside the allowed range")
    return entry.st_dev, entry.st_ino


def image_digest(path, description, maximum=MAX_VERIFIED_IMAGE_BYTES):
    """Hash a bounded disposable image without reading it into memory at once."""
    image_identity(path, description, maximum)
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        length = 0
        while chunk := stream.read(HASH_CHUNK_BYTES):
            length += len(chunk)
            if length > maximum:
                raise ValueError(f"{description}: image grew beyond the verification limit")
            digest.update(chunk)
    return digest.hexdigest()


def verify_unchanged(before, sources, output):
    """Write a proof of input integrity after QEMU has been reaped."""
    after = {label: image_digest(path, label) for label, path in sources.items()}
    changed = sorted(label for label in sources if before[label] != after[label])
    with output.open("x", encoding="utf-8") as report:
        json.dump({"before": before, "after": after, "unchanged": not changed}, report, indent=2)
        report.write("\n")
    if changed:
        raise RuntimeError("input changed during QEMU run: " + ", ".join(changed))


def run(args):
    """Launch both VMs, validate independent logs, and always reap."""
    boot_only = getattr(args, "boot_only", False)
    verify_link = getattr(args, "verify_link", False)
    if verify_link and not boot_only:
        raise ValueError("link evidence is a boot-only check, not a TCP check")
    if not boot_only and not CHALLENGE.fullmatch(args.challenge or ""):
        raise ValueError("challenge must be 32 lowercase hex digits")
    server = image_identity(args.server_disk, "server disk", MAX_GUEST_DISK_BYTES)
    client = image_identity(args.client_disk, "client disk", MAX_GUEST_DISK_BYTES)
    if server == client:
        raise ValueError("provide distinct preconfigured server and client boot images")
    image_identity(args.ovmf_code, "OVMF code")
    image_identity(args.ovmf_vars, "OVMF variables")
    if not 0 < args.timeout <= 300:
        raise ValueError("timeout must be between 1 and 300 seconds")
    sources = {"server disk": args.server_disk, "client disk": args.client_disk,
               "OVMF code": args.ovmf_code, "OVMF variables": args.ovmf_vars}
    before = None
    if args.verify_small_inputs:
        before = {label: image_digest(path, label) for label, path in sources.items()}
    def ready(role, raw):
        return boot_only_ready(raw, role) if boot_only else transcript_ready(raw, role, args.challenge)

    complete = {}
    # Empty new output prevents stale logs (including otherwise valid old tokens).
    args.out.mkdir(parents=True, exist_ok=False)
    deadline = time.monotonic() + args.timeout
    guests = {}
    captures = {}
    scratch = tempfile.TemporaryDirectory(prefix=".qemu-", dir=args.out.resolve())
    try:
        left, right = socket.socketpair()
        with left, right:
            for role, disk, endpoint in (("server", args.server_disk, left),
                                         ("client", args.client_disk, right)):
                serial = args.out / f"{role}.serial"
                vars_copy = args.out / f"{role}.vars.fd"
                shutil.copyfile(args.ovmf_vars, vars_copy)
                fd = endpoint.fileno()
                if verify_link:
                    captures[role] = args.out / f"{role}.pcap"
                command = qemu_command(args.qemu, args.ovmf_code, vars_copy,
                                       disk, serial, role, fd, args.qemu_data, boot_only=boot_only,
                                       capture=captures.get(role))
                # Keep any transient overlay in this run's own output tree.
                # Only the child sees the override, and each role gets its own.
                child_tmp = Path(scratch.name) / role
                child_tmp.mkdir()
                env = dict(os.environ, TMPDIR=str(child_tmp), TEMP=str(child_tmp), TMP=str(child_tmp))
                with (args.out / f"{role}.qemu").open("xb") as diag:
                    proc = subprocess.Popen(command, pass_fds=(fd,),
                                            stdin=subprocess.DEVNULL,
                                            stdout=diag, stderr=diag, env=env)
                guests[role] = (proc, serial)

        while time.monotonic() < deadline:
            for role, (proc, serial) in guests.items():
                complete[role] = ready(role, read_serial(serial))
                status = proc.poll()
                if status is not None:
                    raise RuntimeError(f"{role}: QEMU exited early ({status}); see {args.out}")
            if len(complete) == 2 and all(complete.values()):
                if not verify_link or link_evidence(captures) is not None:
                    break
            time.sleep(0.1)
        else:
            incomplete = ", ".join(role for role in guests if not complete.get(role))
            raise TimeoutError(f"timed out waiting for {incomplete or 'twin Ethernet evidence'}; see {args.out}")
    finally:
        for proc, _ in guests.values():
            if proc.poll() is None:
                proc.terminate()
        for proc, _ in guests.values():
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
        scratch.cleanup()
        if before is not None:
            verify_unchanged(before, sources, args.out / "input-integrity.json")

    # Recheck the final serial bytes after reaping: a first frame does not
    # make a later panic or reboot harmless. Never publish a partial success.
    guest_serial = {}
    for role, (_, serial) in guests.items():
        raw = read_serial(serial)
        if not ready(role, raw):
            raise RuntimeError(f"{role}: final serial log lost required evidence")
        # Latin-1 is a one-to-one round trip even for firmware log bytes.
        # Hash the exact snapshot already validated, not a second read.
        evidence = raw.encode("latin1")
        guest_serial[role] = {"bytes": len(evidence),
                              "sha256": hashlib.sha256(evidence).hexdigest()}

    # A failed cleanup or hash verification must not leave a success report.
    # Write only after both guests have been reaped and all requested checks pass.
    result = {"mode": "desktop-boot-only" if boot_only else "guest-tcp-challenge",
              "tcp_exercised": not boot_only,
              "input_integrity_verified": before is not None,
              "temporary_dir_removed": not Path(scratch.name).exists(),
              "guest_macs": {"server": SERVER_MAC, "client": CLIENT_MAC},
              "guest_serial": guest_serial}
    if verify_link:
        evidence = link_evidence(captures)
        if evidence is None:
            raise RuntimeError("final link captures lost required evidence")
        result["ethernet_link"] = {"kind": "dhcp-discover-observed-at-both-qemu-filters",
                                   "sha256_by_source_mac": evidence,
                                   "guest_application_receive_verified": False}
    if not boot_only:
        result["guest_ips"] = {"server": SERVER_IP, "client": CLIENT_IP}
        result["challenge_sha256"] = hashlib.sha256(bytes.fromhex(args.challenge)).hexdigest()
    report_name = "boot-evidence.json" if boot_only else "tcp-evidence.json"
    with (args.out / report_name).open("x", encoding="utf-8") as report:
        json.dump(result, report, indent=2)
        report.write("\n")


def main():
    """Run the opt-in checker with separately provisioned guest images."""
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("qemu", "ovmf-code", "ovmf-vars", "server-disk", "client-disk", "out"):
        parser.add_argument(f"--{flag}", type=Path, required=True)
    parser.add_argument("--qemu-data", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--challenge", help="fresh 16-byte token in lowercase hex, provisioned into both images")
    mode.add_argument("--boot-only", action="store_true", help="verify two desktops and assigned e1000 MACs; no TCP proof")
    parser.add_argument("--verify-link", action="store_true",
                        help="boot-only: verify each Discover at both isolated QEMU Ethernet filters")
    parser.add_argument("--timeout", default=120, type=int)
    parser.add_argument("--verify-small-inputs", action="store_true",
                        help="record before/after SHA-256, at most 256 MiB per image")
    args = parser.parse_args()
    try:
        run(args)
    except (OSError, ValueError, RuntimeError) as err:
        parser.exit(1, f"Orbita two-guest TCP smoke: {err}\n")
    if args.boot_only:
        if args.verify_link:
            print("Both guest NICs emitted a Discover observed at both virtual link endpoints; no lease or guest socket proof")
        print("Orbita two-guest boot smoke: two software desktops and e1000 MACs verified; TCP not tested")
    else:
        print("Orbita two-guest TCP smoke: headless server and desktop client verified")


if __name__ == "__main__":
    main()
