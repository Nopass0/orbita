#!/usr/bin/env python3
"""Run the isolated OnePlus 6 DTB reader on a single QEMU AArch64 CPU."""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
import shutil
import struct
import subprocess
import tempfile
import time

# Local copies of trusted binaries only. No guest disks or peripherals.
GUI = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
LIMIT = 2 << 20
FIELDS = ("magic", "status", "ram_bytes", "fixed_regions", "fixed_bytes",
          "dynamic_regions", "dynamic_bytes", "width", "height", "stride",
          "banks", "dtb_bytes")


def checked(path, limit):
    if path.is_symlink() or not path.is_file() or not 40 <= path.stat().st_size <= limit:
        raise ValueError("expected a bounded regular local file")
    with path.open("rb") as f:
        data = f.read(limit + 1)
    if not 40 <= len(data) <= limit:
        raise ValueError("invalid file size")
    return data


def binary(name):
    resolved = shutil.which(name)
    if resolved is None:
        raise FileNotFoundError(name)
    return str(Path(resolved).resolve(strict=True))


def run(qemu, base, title, data, expected):
    if struct.unpack_from(">II", data) != (0xd00dfeed, len(data)) or len(data) > LIMIT:
        raise ValueError("expected a single complete DTB")
    out = base / title
    out.mkdir()
    (out / "input.dtb").write_bytes(data)
    args = [
        qemu, "-machine", "virt,gic-version=2,highmem=off", "-accel", "tcg,thread=single",
        "-cpu", "cortex-a72", "-smp", "1", "-m", "1152M", "-nodefaults", "-no-reboot",
        "-display", "none", "-nic", "none", "-serial", "none", "-monitor", "none",
        "-device", "loader,file=../probe.bin,addr=0x80080000,force-raw=on",
        "-device", "loader,file=input.dtb,addr=0x82000000,force-raw=on",
        "-device", "loader,addr=0x80080100,cpu-num=0", "-qmp", "stdio",
    ]
    with subprocess.Popen(args, cwd=out, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        try:
            qmp = GUI["Qmp"](proc.stdout, proc.stdin)
            until = time.monotonic() + 25
            while time.monotonic() < until:
                qmp.call("pmemsave", val=0x80090000, size=96, filename="result.bin")
                b = (out / "result.bin").read_bytes()
                if b[:8] == b"ORBDTB01":
                    break
                time.sleep(.03)
            else:
                raise TimeoutError("missing AArch64 result")
            row = dict(zip(FIELDS, struct.unpack("<8s11Q", b)))
            del row["magic"]
            row["case"] = title
            row["sha256"] = hashlib.sha256(data).hexdigest()
            if row["status"] != expected or row["dtb_bytes"] != len(data):
                raise AssertionError(row)
            qmp.call("quit")
            proc.wait(timeout=8)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
    print(json.dumps(row, sort_keys=True), flush=True)
    return row


def exercise(args):
    probe = checked(args.probe, 65536)
    if probe[56:60] != b"ARM\x64" or struct.unpack_from("<Q", probe, 8)[0] != 0x80000:
        raise ValueError("expected the Orbita ARM64 board probe")
    qemu = binary(args.qemu)
    with tempfile.TemporaryDirectory(prefix="orbita-board-") as directory:
        root = Path(directory)
        (root / "probe.bin").write_bytes(probe)
        original = checked(args.dtb, LIMIT)
        template = run(qemu, root, "reference", original, 0)
        if template["ram_bytes"] or template["width"] or not template["fixed_regions"]:
            raise AssertionError("expected the unmodified enchilada reference tree")
        if args.other:
            run(qemu, root, "different-product", checked(args.other, LIMIT), 2)
        if args.fdtput:
            writer = binary(args.fdtput)
            modified = root / "mock.dtb"
            modified.write_bytes(original)

            def put(kind, node, *values):
                subprocess.run([writer, "-p", "-t", kind, modified, node, *values],
                               check=True, timeout=12)

            # These values exercise metadata validation. They do not create
            # RAM, a panel or peripherals on the virtual machine.
            put("x", "/memory@80000000", "reg", "0", "80000000", "0", "80000000")
            def framebuffer(address):
                node = f"/chosen/framebuffer@{address:x}"
                put("s", node, "compatible", "simple-framebuffer")
                put("s", node, "format", "x8r8g8b8")
                for name, value in (("width", 1080), ("height", 2280), ("stride", 4320)):
                    put("i", node, name, str(value))
                put("x", node, "reg", "0", f"{address:x}", "0", "a00000")

            ram = modified.read_bytes()
            framebuffer(0x98000000)
            filled = run(qemu, root, "synthetic-handoff", checked(modified, LIMIT), 0)
            values = [filled[k] for k in ("ram_bytes", "banks", "width", "height", "stride")]
            if values != [1 << 31, 1, 1080, 2280, 4320]:
                raise AssertionError(filled)
            for k in ("fixed_regions", "fixed_bytes", "dynamic_regions", "dynamic_bytes"):
                if filled[k] != template[k]:
                    raise AssertionError(f"firmware reservation changed: {k}")
            for name, address in (("smem", 0x86000000), ("modem", 0x90000000)):
                modified.write_bytes(ram)
                framebuffer(address)
                run(qemu, root, f"reserved-{name}-conflict", checked(modified, LIMIT), 5)
    print("ARM64_BOARD_READER_PASS", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", required=True, type=Path)
    parser.add_argument("--dtb", required=True, type=Path)
    parser.add_argument("--other", type=Path, help="reference DTB for a different product")
    parser.add_argument("--fdtput", help="also check synthetic metadata on a temporary copy")
    parser.add_argument("--qemu", default="qemu-system-aarch64")
    exercise(parser.parse_args())
