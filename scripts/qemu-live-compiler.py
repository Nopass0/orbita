#!/usr/bin/env python3
"""Exercise the live image, optionally across two cold boots on an isolated copy."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))
fixture = runpy.run_path(str(Path(__file__).with_name("live-profile-fixture.py")))


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def verify_profile_bounds(original, written):
    """Compare all bytes outside the writable banks, even on the second boot."""
    first, length, _ = fixture["profile_extent"](original)
    size = original.stat().st_size
    assert written.stat().st_size == size
    with original.open("rb") as source, written.open("rb") as stick:
        # Include both the deployment marker and unused trailing sector.
        for start, end in ((0, first + 512), (first + length - 512, size)):
            source.seek(start)
            stick.seek(start)
            for pos in range(start, end, 1024 * 1024):
                n = min(1024 * 1024, end - pos)
                assert source.read(n) == stick.read(n), f"modified bytes outside profile near {pos}"


def internal_stats(q):
    """Track guest-visible I/O, including reads that a final digest cannot detect."""
    fields = ("rd_bytes", "wr_bytes", "rd_operations", "wr_operations", "flush_operations")
    guards = {"sata", "nv", "vblk"}
    stats = {row["device"]: tuple(row["stats"][field] for field in fields)
             for row in q.call("query-blockstats") if row.get("device") in guards}
    if stats.keys() != guards:
        raise RuntimeError(f"expected all guard disks in query-blockstats: {stats}")
    return stats


def live_writes(q):
    """The backend count independently checks what the guest actually skipped."""
    return next(row["stats"]["wr_bytes"] for row in q.call("query-blockstats")
                if row.get("device") == "live")


def started(text):
    """Stop immediately on a firmware fallback, before sampling OS counters."""
    if "UEFI entry reached" in text:
        return True
    if "UEFI Interactive Shell" in text:
        lines = [s for s in text.splitlines() if "failed to load" in s]
        raise RuntimeError("firmware did not enter Orbita, " + (lines[-1] if lines else "entered EFI Shell"))
    return False


def verify_written(text, actual):
    """Check sector padding, one committed header and full blocks skipped."""
    status = re.search(r"usb: saved generation=\d+ clean used=(\d+) capacity=\d+ "
                       r"reused=(\d+)(?: save_ms=[0-9.]+)?", text)
    assert status, text[-1200:]
    used, reused = map(int, status.groups())
    assert used > 0 and 0 <= reused <= used and reused % 32768 == 0
    expected = ((used + 511) // 512 + 1) * 512 - reused
    assert actual == expected, f"guest claimed {expected} written bytes, QMP measured {actual}"
    return status[0], reused


# The two repository examples deliberately return distinct nonzero codes.
SAMPLES = (
    ("hello.orbimg", "Linux", 23, "ORBIMG", 473, b"Hello from Linux\n"),
    ("hello.exe", "Windows", 27, "PE32+", 2048, b"Hello from Windows\r\n"),
)


def sample_result(log, sample):
    name, platform, status, kind, size, message = sample
    rows = [line for line in log.splitlines() if line.startswith("native: ")]
    details = {}
    if len(rows) == 1 and "packages: read on demand" in log:
        raise ValueError(f"missing test-kit console markers for {name}")
    if len(rows) == 3:
        # Test-kit firmware additionally logs the original file and byte counts.
        read = re.search(rf"^packages: read on demand bytes={size} cluster=[1-9]\d*$", log, re.M)
        image = re.fullmatch(rf"native: {re.escape(kind)} console bytes={size} regions=[1-9]\d*", rows[0])
        if (not read or not image or read.start() > log.index(rows[0])
                or rows[-1] != f"native: {kind} streams stdout={len(message)} stderr=0"):
            raise ValueError(f"wrong source or streams for {name}")
        details = {"bytes": size, "stdout_bytes": len(message)}
        rows = rows[1:2]
    record = len(rows) == 1 and re.fullmatch(
        rf"native: {platform} ring3 pid=([1-9]\d*) calls=([1-9]\d*) exit={status} "
        r"load_ms=(\d+) run_ms=(\d+) peak_threads=1 unknown=0", rows[0])
    if not record or any(marker in log for marker in (
            "compat offloaded", "app elf exited", "desktop: load elf", "native stderr:", "unowned frame")):
        raise ValueError(f"wrong execution path or exit code for {name}")
    pid, calls, load, runtime = map(int, record.groups())
    return dict(pid=pid, calls=calls, exit=status, load_ms=load, run_ms=runtime, **details)


def exercise_samples(q, log, out, command):
    results = {}
    for sample in SAMPLES:
        name, platform = sample[:2]
        pos = command(f"/pkg/{name}", delay=0)
        ui["wait_for"](log, 100, lambda text: f"native: {platform} ring3 pid=" in text[pos:], name)
        ui["wait_for_gui_cycles"](log, 2, timeout=100)
        results[name] = sample_result(ui["read_serial"](log)[pos:], sample)
        q.call("screendump", filename=str((out / f"sample-{platform.lower()}.ppm").resolve()))
    if len({result["pid"] for result in results.values()}) != len(results):
        raise ValueError("native samples did not use separate processes")
    (out / "native-samples.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    print("Live native samples", results, flush=True)


def exercise(q, log, out, phase=0, bridge=False, dma32=False, large_mib=0, same_poll=False,
             extra_commands=0, native_samples=False):
    def keys(*codes):
        q.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes], **{"hold-time": 60})
        time.sleep(.19)

    def wait(marker, offset=0):
        return ui["wait_for"](log, 100, lambda s: marker in s[offset:], marker)

    def command(line, expected=None, delay=.6):
        pos = len(ui["read_serial"](log))
        for char in line:
            keys(*{" ": ("spc",), ".": ("dot",), "-": ("minus",), "/": ("slash",)}.get(char, (char,)))
        keys("ret")
        if not expected:
            time.sleep(delay)
            return pos
        result = wait("[app] exit ring3 code=", pos)[pos:]
        assert "[app] exit ring3 code=0" in result and expected in result, result[-800:]
        print(line, expected, flush=True)
        time.sleep(.7)

    ui["wait_for"](log, 100, started, "UEFI entry reached")
    guard_start = internal_stats(q)
    boot = wait("gui timings backend=gop")
    assert "live USB (internal storage disabled; verified USB profile only)" in boot
    packages = 15 + extra_commands + (len(SAMPLES) if native_samples else 0)
    assert f"pkg delivery staged {packages} bundle(s) from embedded live image" in boot
    assert "desktop: v8 runtime pinned (direct ORBIMG)" in boot
    assert "desktop: v8 terminal protocol enabled" in boot
    if dma32:
        assert "usb: DMA32 pool pages=" in boot
        assert "dma64=false dma32_pool=true" in boot
    if phase in (1, 2, 4, 5, 7):
        assert "usb: persistent generation=" in boot, boot[-1500:]
        path = re.search(r"usb: opening boot disk root_port=1 interface=0 bridges=(\d+) bdf=([0-9a-f]{2}):", boot)
        assert path and int(path[1]) == int(bridge) and (path[2] != "00") == bridge, boot[-1500:]
        print(path[0], flush=True)
    if "firmware_aps=3" in boot:
        assert "smp AP bring-up started_cpus=4" in boot
        assert "smp parallel self-test workers=3" in boot and "checksum_ok=true" in boot
        assert "gui parallel raster complete" in boot
    if phase in (1, 2, 5, 6, 7):
        assert "usb: Keyboard port=" in boot and "usb: Mouse port=" in boot
    if phase == 6:
        assert "usb: RAM only: USB state out of memory" in boot, boot[-1500:]
        memory = re.search(r"usb: profile needs (\d+) bytes, restore budget=(\d+)", boot)
        assert memory and int(memory[1]) > int(memory[2])
        print(memory[0], flush=True)
    if phase == 3:
        assert "usb: enumeration complete disks=2" in boot
        if bridge:
            assert boot.count("usb: Storage port=1 ") == 2, "expected matching USB root ports on distinct controllers"
        assert "usb: RAM only: ambiguous USB storage" in boot
    if phase in (2, 5, 7):
        assert "theme=light wallpaper=lagoon cursor=42" in boot, boot[-1900:]
        assert "usb: persistent generation=0 " not in boot
        if large_mib:
            restored = re.search(r"usb: profile restored bytes=(\d+) budget=\d+ load_ms=[0-9.]+", boot)
            assert restored and int(restored[1]) > large_mib * 1024 * 1024
            print(restored[0], flush=True)
    keys("ctrl", "alt", "t")
    wait("desktop: builtin terminal opened window=")
    time.sleep(1)
    q.call("screendump", filename=str((out / "terminal.ppm").resolve()))
    time.sleep(1)
    if native_samples:
        exercise_samples(q, log, out, command)
    if phase == 4:
        # Same port, controller, partition, contents and installation marker,
        # but a new enumeration must not inherit the old session's access.
        pos = len(ui["read_serial"](log))
        if same_poll:
            q.call("stop")
        try:
            q.call("device_del", id="bootusb")
            if not same_poll:
                wait("usb: detach port=1 ", pos)
            q.call("device_add", driver="usb-storage", drive="second",
                   bus="xhci.0", id="replacement", port="1")
        finally:
            if same_poll:
                q.call("cont")
        if same_poll:
            wait("usb: detach port=1 ", pos)
        wait("usb: Storage port=1 ", pos)
    if phase == 7:
        # First save after cold restore targets the uncached inactive bank.
        # Stop during a real transfer, before the commit header can be sent.
        before = live_writes(q)
        pos = command("cursor 43", delay=0)
        wait("usb: saving generation=", pos)
        deadline = time.monotonic() + 15
        while live_writes(q) == before and time.monotonic() < deadline:
            time.sleep(.02)
        q.call("stop")
        try:
            progress = live_writes(q) - before
            assert 0 < progress < large_mib * 1024 * 1024, f"not inside a write: {progress} bytes"
            q.call("device_del", id="bootusb")
        finally:
            q.call("cont")
        failure = wait("usb: USB save failed:", pos)[pos:]
        assert "RAM only" in failure, failure[-1300:]
        print("USB removed after", progress, "written bytes, save failure confirmed", flush=True)
        command("usb status")
        assert "usb: saved generation=" not in ui["read_serial"](log)[pos:]
    elif phase == 6:
        command("cursor 42")
        command("usb sync")
        command("usb status")
    else:
        if phase not in (2, 5):
            command("cc --memory", "24 MiB, 6144 pages OK!")
            command("cc --demo", "demo.c -> demo.orbexec")
        command("run demo.orbexec", "[app] Orbita native compiler OK")
    if phase == 4:
        wait("usb: USB save failed: no USB disk. RAM only", pos)
    if phase == 1:
        # TCG may spend several seconds on the first uncached background.
        # Drive the test from guest acknowledgements so the next keystrokes
        # cannot queue up during a repaint or hide an unsaved preference.
        for change in ("theme light", "cursor 42", "wallpaper lagoon", "usb sync"):
            wait("usb: saved generation=", command(change))
            print(change, "saved", flush=True)
    if phase in (2, 5) and large_mib:
        # The first sequence warms both banks. After the next cold boot,
        # the second write must reuse the just-verified active bank.
        for value in ((43, 44, 42) if phase == 5 else (43, 42)):
            before = live_writes(q)
            command_start = time.monotonic()
            pos = command(f"cursor {value}")
            result = wait("usb: saved generation=", pos)
            actual = live_writes(q) - before
            status, reused = verify_written(result[pos:], actual)
            print(status, "written_bytes=", actual,
                  "command_and_save_s=", round(time.monotonic() - command_start, 3), flush=True)
        assert reused >= large_mib * 900000, "expected reuse in the warmed inactive bank"
    if phase in (2, 5):
        command("usb status")
        wait("usb: Keyboard first input")
        wait("usb: ejected generation=", command("usb eject"))
        time.sleep(.3)
    q.call("screendump", filename=str((out / "compiler.ppm").resolve()))
    guard_end = internal_stats(q)
    (out / "disk-stats.json").write_text(
        json.dumps({"at_uefi_entry": guard_start, "before_quit": guard_end}, indent=2) + "\n", encoding="ascii")
    assert guard_end == guard_start, f"internal disk I/O after UEFI entry: {guard_start} -> {guard_end}"
    print("No SATA/NVMe/virtio-blk read, write or flush count change after UEFI entry", guard_end, flush=True)
    text = ui["read_serial"](log)
    if phase == 6:
        assert "usb: saving generation=" not in text and "usb: saved generation=" not in text
    assert text.count("UEFI entry reached") == 1
    for forbidden in ["driver ahci-storage bound", "orbitafs medium=", "vfs sync wrote",
                      "package staging failed", "panic", "exit=139"]:
        assert forbidden not in text.lower(), forbidden


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("code", type=Path)
    parser.add_argument("variables", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--native-samples", action="store_true",
                        help="run both built-in hello samples, counted separately from --extra-commands")
    parser.add_argument("--extra-commands", type=int, default=0,
                        help="additional ORBIMG tools beyond the stock 14 packages and V8")
    parser.add_argument("--accel", default="tcg")
    parser.add_argument("--controller", choices=("qemu-xhci", "nec-usb-xhci"), default="qemu-xhci")
    parser.add_argument("--bridge", action="store_true",
                        help="place the USB controller on a secondary PCIe bus")
    parser.add_argument("--dma32", action="store_true", help="require an xhci-dma32 build with 4 GiB RAM")
    parser.add_argument("--interrupt-write", action="store_true",
                        help="unplug the USB copy during a large write, require recovery of the prior bank")
    parser.add_argument("--same-poll", action="store_true",
                        help="replace the boot device between guest scans while all vCPUs are paused")
    parser.add_argument("--large-profile-mib", type=int, default=0,
                        help="inject synthetic files into --persistent's temporary copy, then boot and verify twice")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--persistent", action="store_true",
                        help="boot a writable COPY twice with USB HID and no PS/2")
    mode.add_argument("--low-memory", action="store_true",
                      help="use a prefilled image at 384 MiB RAM, require safe RAM-only fallback")
    mode.add_argument("--ambiguous", action="store_true",
                      help="attach a second identical writable USB copy, require RAM fallback")
    mode.add_argument("--replace", action="store_true",
                      help="replace the boot drive at runtime with an identical writable clone")
    args = parser.parse_args()
    if args.extra_commands < 0:
        parser.error("--extra-commands cannot be negative")
    out = args.output
    if args.interrupt_write and args.large_profile_mib < 32:
        parser.error("--interrupt-write requires --persistent and --large-profile-mib of at least 32")
    if args.same_poll and not args.replace:
        parser.error("--same-poll requires --replace")
    if args.low_memory and args.dma32:
        parser.error("--low-memory cannot use the 4 GiB diagnostic profile")
    if args.large_profile_mib and (not args.persistent or not 1 <= args.large_profile_mib <= 511):
        parser.error("--large-profile-mib requires --persistent and 1–511 MiB")
    if not all(p.is_file() and "," not in str(p) for p in [args.image, args.code, args.variables]):
        parser.error("use regular input files, without commas")
    if "," in str(out):
        parser.error("invalid output path")
    out.mkdir(parents=True, exist_ok=False)
    sata, nvme, vblk = out / "sata.raw", out / "nvme.raw", out / "virtio.raw"
    for file in (sata, nvme, vblk):
        with file.open("xb") as f:
            f.write((file.name.encode() * 512)[:2048])
            f.seek(3 * 1024 * 1024)
            f.write(b"preserve my data")
            f.truncate(24 * 1024 * 1024)
    before = list(map(digest, (sata, nvme, vblk, args.image)))
    image = args.image
    if args.low_memory:
        layout = fixture["profile_extent"](args.image)
        with args.image.open("rb") as src:
            fixture["newest"](src, layout)
    if args.persistent or args.ambiguous or args.replace or args.low_memory:
        image = out / "stick.img"
        shutil.copyfile(args.image, image)
    shutil.copyfile(args.variables, out / "vars.fd")
    log = out / "serial.log"
    controller = (["-device", "pcie-root-port,id=usbroot,bus=pcie.0,chassis=1,slot=1",
                   "-device", f"{args.controller},id=xhci,bus=usbroot,addr=0x0"]
                  if args.bridge else ["-device", f"{args.controller},id=xhci"])
    qemu = [
        args.qemu, "-machine", "q35,i8042=off" if args.persistent or args.low_memory else "q35",
        "-accel", args.accel, "-cpu", "max",
        "-m", "4096M" if args.dma32 else "384M" if args.low_memory else "768M", "-smp", "4",
        "-vga", "std", "-fw_cfg", "opt/ovmf/XResolution,string=1920", "-fw_cfg", "opt/ovmf/YResolution,string=1080",
        "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
        "-drive", f"if=pflash,format=raw,file={out}/vars.fd",
        *controller, "-drive", f"file={image},format=raw,if=none,readonly={'on' if image == args.image else 'off'},id=live",
        "-device", "usb-storage,id=bootusb,bus=xhci.0,drive=live,port=1,bootindex=1",
        "-drive", f"file={sata},format=raw,if=none,id=sata", "-device", "ich9-ahci,id=extra",
        "-device", "ide-hd,drive=sata,bus=extra.0",
        "-drive", f"file={nvme},format=raw,if=none,id=nv", "-device", "nvme,drive=nv,serial=orbita-guard",
        "-drive", f"file={vblk},format=raw,if=none,id=vblk",
        "-device", "virtio-blk-pci,drive=vblk,disable-legacy=on",
        "-netdev", "user,id=net", "-device", "e1000,netdev=net", "-display", "none",
        "-serial", f"file:{log}", "-boot", "strict=on", "-no-reboot", "-qmp", "stdio",
    ]
    if args.persistent or args.low_memory:
        qemu.extend(["-device", "usb-kbd,bus=xhci.0,port=2", "-device", "usb-mouse,bus=xhci.0,port=3"])
    if args.ambiguous or args.replace:
        clone = out / "second.img"
        shutil.copyfile(args.image, clone)
        qemu.extend(["-drive", f"file={clone},format=raw,if=none,id=second"])
        if args.ambiguous and args.bridge:
            # Matching port, interface, partition and installation marker
            # reached through another PCI function on another bus.
            qemu.extend(["-device", "nec-usb-xhci,id=guardxhci",
                         "-device", "usb-storage,bus=guardxhci.0,drive=second,port=1"])
        elif args.ambiguous:
            qemu.extend(["-device", "usb-storage,bus=xhci.0,drive=second,port=4"])

    def boot(phase):
        current = {2: out / "restart", 5: out / "large", 7: out / "unplug"}.get(phase, out)
        if current != out:
            current.mkdir()
            shutil.copyfile(args.variables, out / "vars.fd")
            qemu[qemu.index("-serial") + 1] = f"file:{current}/serial.log"
        with subprocess.Popen(qemu, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            try:
                q = ui["Qmp"](proc.stdout, proc.stdin)
                exercise(q, current / "serial.log", current, phase, args.bridge,
                         args.dma32, args.large_profile_mib, args.same_poll, args.extra_commands,
                         args.native_samples)
                q.call("quit")
                proc.wait(timeout=90)
            finally:
                if proc.poll() is None:
                    proc.terminate()
    try:
        boot(1 if args.persistent else 3 if args.ambiguous else 4 if args.replace else 6 if args.low_memory else 0)
        if args.persistent:
            assert digest(image) != before[-1]
            verify_profile_bounds(args.image, image)
            if args.large_profile_mib:
                baseline = fixture["seed_test_files"](out, args.large_profile_mib)
                verify_profile_bounds(args.image, image)
                if args.interrupt_write:
                    boot(7)
                    verify_profile_bounds(args.image, image)
                    prior = fixture["check_test_files"](image, args.large_profile_mib, baseline)
                    assert prior == baseline, "failed write advanced the USB generation"
                boot(5)
                verify_profile_bounds(args.image, image)
                saved = fixture["check_test_files"](image, args.large_profile_mib, baseline + 3)
            boot(2)
            verify_profile_bounds(args.image, image)
            if args.large_profile_mib:
                fixture["check_test_files"](image, args.large_profile_mib, saved + 2)
            print("USB profile and compiled program restored after cold restart")
    finally:
        after = list(map(digest, (sata, nvme, vblk, args.image)))
        assert before == after, "Live USB or disposable disk was modified"
        if args.low_memory:
            assert digest(image) == before[-1], "A memory failure modified a USB bank"
            print("Populated USB copy unchanged after a memory-limited restore", flush=True)
        if args.ambiguous or args.replace:
            assert digest(image) == digest(clone) == before[-1]
            print("Both writable USB clones unchanged, RAM fallback confirmed")
        print("unchanged SHA-256 (SATA, NVMe, virtio-blk, original USB)", *after)


if __name__ == "__main__":
    main()
