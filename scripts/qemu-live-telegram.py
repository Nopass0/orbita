#!/usr/bin/env python3
"""Boot the Telegram Live image using the USB path and three internal disk sentinels.

The boot image and firmware code are read-only. All writable disks are
created here as ordinary files. The guest has no network interface.
"""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import time

SCRIPTS = Path(__file__).resolve().parent
VM = runpy.run_path(str(SCRIPTS / "qemu-native-app.py"))
USB = runpy.run_path(str(SCRIPTS / "qemu-live-compiler.py"))
APP = runpy.run_path(str(SCRIPTS / "elf_telegram.py"))
LIVE = runpy.run_path(str(SCRIPTS / "make-live-usb.py"))
COMMANDS = runpy.run_path(str(SCRIPTS / "usb_commands.py"))


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def proof(q, out, timeout, expect_v8, low_memory, expect_commands=False):
    log = out / "serial.log"
    wait = VM["wait_for"]
    wait(log, timeout, USB["started"], "UEFI entry")
    before = USB["internal_stats"](q)
    writes = USB["live_writes"](q)
    text = wait(log, timeout, lambda s: "gui first frame" in s, "Live desktop")
    required = [LIVE["LIVE_MARKER"].decode("ascii"), "bundle(s) from embedded live image"]
    if expect_v8:
        required += ["desktop: v8 runtime pinned (direct ORBIMG)", "desktop: v8 module protocol enabled"]
    if any(key in text for key in ("linux: Telegram desktop table pinned",
                                   "usb: reading TELEGRAM.ORB", "linux: Telegram package read ")):
        raise ValueError("the boot path loaded the optional application")
    registered = ["usb: Telegram boot partition registered for on-demand reads",
                  "linux: Telegram launch source registered"]
    if low_memory:
        required.append("usb: Telegram skipped (requires a 640 MiB heap)")
        if any(key in text for key in registered):
            raise ValueError("the low-memory path offered the optional profile")
    else:
        required += registered
    for marker in required:
        if marker not in text:
            raise ValueError(f"missing boot marker: {marker}")
    gui = runpy.run_path(str(SCRIPTS / "gui-smoke.py"))
    gui["wait_for_gui_cycles"](log, 2)
    q.call("screendump", filename=str(out / "desktop.ppm"))
    result = {"low_memory": low_memory, "v8_required": expect_v8, "timings_ms": {}}
    if not low_memory:
        result["launch_medium"] = {"device": "live"}
        text = APP["desktop"](q, out, log, VM, timeout, timings=result["timings_ms"],
                              native=True, launcher=True, settings=True, medium=result["launch_medium"])
        result["guest"] = APP["native_measurements"](text, True, True)
    else:
        def key(*codes, hold=145):
            q.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                   **{"hold-time": hold})
        key("meta_l")
        gui["wait_for_gui_cycles"](log, 2)
        gui["type_console_text"]("telegram", key)
        gui["wait_for_gui_cycles"](log, 2)
        q.call("screendump", filename=str(out / "missing.ppm"))
        key("ret")
        gui["wait_for_gui_cycles"](log, 2)
        text = VM["read_serial"](log)
        if "TG1 " in text or "desktop: load telegram" in text or "launcher requested telegram" in text:
            raise ValueError("missing package appeared as a runnable program")
    if expect_commands:
        result["command_pids"] = COMMANDS["commands"](q, out, log, gui)
        text = VM["read_serial"](log)
    for denied in ("driver ahci-storage bound", "orbitafs medium=", "vfs sync wrote",
                   "kernel fault", "Orbita OS panic", "PANIC:", "Exception Type"):
        if denied in text:
            raise ValueError(f"unexpected storage activity or fault: {denied}")
    after = USB["internal_stats"](q)
    end_writes = USB["live_writes"](q)
    result["disk"] = {"entry": before, "end": after, "usb_wr_bytes": [writes, end_writes]}
    if before != after or writes or end_writes:
        raise ValueError(f"unexpected disk activity: {result['disk']}")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("image", "code", "variables", "output"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--timeout", type=int, default=1200)
    parser.add_argument("--expect-v8", action="store_true")
    parser.add_argument("--expect-commands", action="store_true",
                        help="also check a Windows to Linux binary pipe using xxd-win, xxd and hello")
    parser.add_argument("--low-memory", action="store_true",
                        help="force the 1.5 GiB fallback, check the desktop and missing launcher")
    args = parser.parse_args()
    image, code, variables, out = [p.resolve() for p in (args.image, args.code, args.variables, args.output)]
    if not all(p.is_file() and "," not in str(p) for p in (image, code, variables)) or "," in str(out):
        parser.error("use local regular files and paths without commas")
    out.mkdir(parents=True)
    shutil.copyfile(variables, out / "vars.fd")
    guards = [out / name for name in ("sata.raw", "nvme.raw", "virtio.raw")]
    for path in guards:
        with path.open("xb") as file:
            file.write(path.name.encode("ascii") * 300)
            file.seek(11 * 1024 * 1024)
            file.write(b"internal drive sentinel")
            file.truncate(24 * 1024 * 1024)
    hashes = {path: digest(path) for path in [image, code, variables, *guards]}
    memory = 1536 if args.low_memory else 4096
    cmd = [
        args.qemu, "-machine", "q35", "-accel", "tcg", "-cpu", "max", "-m", str(memory), "-smp", "1",
        "-vga", "std", "-fw_cfg", "opt/ovmf/XResolution,string=1920", "-fw_cfg", "opt/ovmf/YResolution,string=1080",
        "-drive", f"if=pflash,format=raw,readonly=on,file={code}",
        "-drive", f"if=pflash,format=raw,file={out/'vars.fd'}",
        "-device", "qemu-xhci,id=xhci", "-device", "usb-ehci,id=ehci",
        "-drive", f"file={image},format=raw,if=none,readonly=on,id=live",
        "-device", "usb-storage,id=bootusb,bus=xhci.0,drive=live,port=1,bootindex=1",
        "-drive", f"file={guards[0]},format=raw,if=none,id=sata", "-device", "ich9-ahci,id=extra",
        "-device", "ide-hd,drive=sata,bus=extra.0",
        "-drive", f"file={guards[1]},format=raw,if=none,id=nv", "-device", "nvme,drive=nv,serial=orbita-guard",
        "-drive", f"file={guards[2]},format=raw,if=none,id=vblk",
        "-device", "virtio-blk-pci,drive=vblk,disable-legacy=on",
        "-nic", "none", "-device", "virtio-tablet-pci", "-device", "virtio-rng-pci",
        "-display", "none", "-serial", f"file:{out/'serial.log'}",
        "-boot", "strict=on", "-no-reboot", "-qmp", "stdio",
    ]
    start = time.monotonic()
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        try:
            q = VM["Qmp"](proc.stdout, proc.stdin)
            try:
                result = proof(q, out, args.timeout, args.expect_v8, args.low_memory, args.expect_commands)
            except Exception:
                if proc.poll() is None:
                    q.call("screendump", filename=str(out / "failure.ppm"))
                raise
            q.call("quit")
            proc.wait(timeout=20)
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
            for path, expected in hashes.items():
                if digest(path) != expected:
                    raise RuntimeError(f"file changed: {path}")
    result.update(elapsed_s=round(time.monotonic()-start, 3), memory_mib=memory, cpus=1,
                  sha256=hashes[image], guards_unchanged=True)
    (out / "result.json").write_text(json.dumps(result, indent=2)+"\n", encoding="ascii")
    print("LIVE_TELEGRAM_LOW_MEMORY_PASS" if args.low_memory else "LIVE_TELEGRAM_PASS")


if __name__ == "__main__":
    main()
