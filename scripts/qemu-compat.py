#!/usr/bin/env python3
"""Check two local console programs on an isolated disposable Orbita disk.

The files are built from tests/examples without foreign libraries. The default scenario
checks native Linux, Win64 and Win32 launches. --native-linux exercises direct ring-3 syscalls.
--native-files also verifies the PE32+ entry and Linux argument vector.
--import-files imports PE32+ in Orbita and runs both ORBIMG versions.
--reject-sources first checks that two pre-migration files remain inert.
QEMU receives no network or external media.
"""
from pathlib import Path
import runpy
import re
import subprocess

from gui_fixture import actions, arguments, changed, gui, run, touch


def require(value, detail):
    if not value:
        raise RuntimeError(detail)


def exercise(qmp, out, root, verifier, *, portrait, direct=False, win64=False, imported=False, require_image=False,
             reject_sources=False):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "compat")

    def command(line):
        def send(*codes, hold):
            if len(codes) == 1:
                codes = {";": ("semicolon",), "$": ("shift", "4"),
                         "?": ("shift", "slash")}.get(codes[0], codes)
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](line, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1)

    if portrait:
        mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
        phone = mobile["Phone"](qmp, out, root)
        mobile["developer_page"](phone, enable=True, prefix="compat-")
        phone.tap(175, 298)

        def phone_frame(name):
            phone.settle(2)
            return phone.frame("compat-" + name)

        capture = phone_frame
        difference = mobile["fraction"]
        area = (23, 137, 443, 354)
        approve = lambda: phone.tap(334, 944)
    else:
        gui["wait_ready"](serial, "software", 120)
        key("ctrl", "alt", "t")
        difference = changed
        area = (655, 392, 1201, 721)
        approve = lambda: touch(qmp, 1024, 755)

    start = capture("terminal")
    if reject_sources:
        raw = (Path(__file__).resolve().parents[1] /
               "crates/orbita-compat/tests/examples/hello.elf").read_bytes()
        for name in ("old", "renamed.orbimg"):
            persisted(name, raw)
        for label, line in (("path", "./old"), ("alias", "bg ./renamed.orbimg"),
                            ("review", "compat run old"), ("convert", "compat import old copy.orbimg")):
            command(line)
            command("echo $? > status" + label)
            require(persisted("status" + label).strip() == b"1", f"source accepted by {label}")
        capture("refused")
        request = subprocess.run([verifier, "read", root / "disk.img", "/home/user/copy.orbimg"],
                                 capture_output=True, timeout=5)
        require(request.returncode == 3, "conversion wrote a file or could not verify absence")
        for name in ("old", "renamed.orbimg"):
            persisted(name, raw)
        boot = serial.read_text(errors="replace")
        require(not any(marker in boot for marker in ("native: Linux ring3", "native: Windows ring3",
                    "native: ORBIMG console", "compat offloaded", "desktop: load elf")),
                "unconverted input reached an execution service")
        print("ORBITA_SOURCE_REJECTION_PASS", flush=True)
    linux, windows = "hello.orbimg", "hello.exe"
    source = persisted(linux)
    require(source == (Path(__file__).resolve().parents[1] / "assets/test-kit" / linux).read_bytes()
            and source.startswith(b"ORBIMG\x02\x01") and b"\x7fELF" not in source,
            "wrong Linux fixture or unconverted source")
    if direct:
        if imported:
            command(f"compat import {windows} win.orbimg; pwd")
            image = persisted("win.orbimg")
            require(image.startswith(b"ORBIMG\x02\x01"), "expected native x64 console image")
            (out / "lin.orbimg").write_bytes(source)
            (out / "win.orbimg").write_bytes(image)
            windows = "win.orbimg"
            capture("imported")
        command(f"./{linux} > direct; pwd")
        persisted("direct", b"Hello from Linux\n")
        command("cat direct")
        capture("direct")
        if win64:
            command(f"./{windows} > directwin; pwd")
            persisted("directwin", b"Hello from Windows\r\n")
            command("cat directwin")
            capture("direct-win64")
            # Exercise Linux again after reclaiming the Windows memory map.
            command(f"./{linux} 42 > args; pwd")
            persisted("args", b"Hello from Linux42\n")
            command("cat args")
            capture("direct-args")
        log = serial.read_text(errors="replace")
        require(log.count("UEFI entry reached") == 1
                and not any(bad in log for bad in (
                    "PANIC:", "Exception Type", "pkg install finished", "app elf exited",
                    "desktop: load elf", "[app] elf:", "paging: rejected unowned frame")),
                "expected one clean boot without a userspace binary handler")
        records = re.findall(r"native: (Linux|Windows) ring3 pid=(\d+) calls=(\d+) exit=(\d+) "
                             r"load_ms=(\d+) run_ms=(\d+)", log)
        expected = [("Linux", "23")]
        if win64:
            expected += [("Windows", "27"), ("Linux", "23")]
        require([(row[0], row[3]) for row in records] == expected
                and len(set(row[1] for row in records)) == len(expected)
                and all(int(row[2]) >= 3 for row in records),
                f"unexpected native process results {records!r}")
        if require_image:
            images = re.findall(r"^native: ORBIMG console bytes=(\d+) regions=(\d+)", log, re.M)
            require(len(images) == len(expected) and all(
                int(size) > 32 and 1 <= int(rows) <= 128 for size, rows in images),
                "each process must enter through an ORBIMG plan")
            if win64:
                require(images[0] == images[2] != images[1], "inconsistent console images")
            print("ORBITA_CONSOLE_IMAGE_ENTRY_PASS", flush=True)
        for platform, pid, calls, status, load, elapsed in records:
            print(f"{platform} pid={pid} calls={calls} exit={status} load_ms={load} run_ms={elapsed}")
        print("ORBITA_LINUX_DIRECT_PASS", flush=True)
        if win64:
            print("ORBITA_WIN64_DIRECT_PASS", flush=True)
        if imported:
            print("ORBITA_CONSOLE_IMPORT_PASS", flush=True)
        return
    command("compat inspect hello.exe > report")
    report = persisted("report")
    require(b"PE32+" in report and b"signature unverified" in report
            and b"GetStdHandle" in report and b"Hello from" not in report,
            "unexpected PE inspection")
    # Review and execution are distinct. Opening a card must not repeat
    # either command or send an extra request to an interpreter worker.
    command("compat run hello.orbimg > linux; pwd")
    persisted("linux", b"Hello from Linux\n")
    command("compat run hello.exe > windows; pwd")
    persisted("windows", b"Hello from Windows\r\n")
    command("compat inspect hello32.exe > report32")
    report32 = persisted("report32")
    require(b"PE32 " in report32 and b"x86" in report32 and b"x86-64" not in report32
            and b"PE32+" not in report32 and b"WriteFile" in report32,
            "the Win32 review was not decoded independently")
    command("compat run hello32.exe > windows32; pwd")
    persisted("windows32", b"Hello from Windows\r\n")
    command("cat linux windows windows32")
    terminal = capture("transcripts")
    command("compat open hello.exe")
    review = capture("review")
    require(difference(terminal, review, area) > 0.07, "review missing")
    marker = "compat offloaded to AP worker"
    log = serial.read_text(errors="replace")
    require(marker not in log and log.count("native: Windows ring3") == 2
            and log.count("native: PE32 ring3") == 1
            and log.count("native: Linux ring3") == 1, "unexpected run count before confirmation")
    approve()
    result = capture("result")
    require(difference(review, result, area) > 0.02, "program transcript missing")
    log = serial.read_text(errors="replace")
    require(marker not in log and log.count("native: Windows ring3") == 3
            and log.count("native: PE32 ring3") == 1,
            "confirmation did not start a second native Win64 process")
    if not portrait:
        key("ctrl", "w")
        gui["wait_for_gui_cycles"](serial, 2)
        command("compat run hello.orbimg")
        command("compat run hello.exe")
        command("compat run hello32.exe")
        done = capture("interactive")
        require(difference(start, done, (474, 186, 1280, 851)) > 0.005,
                "interactive terminal output did not change")
    log = serial.read_text(errors="replace")
    require(log.count("UEFI entry reached") == 1, "unexpected reboot")
    require("PANIC:" not in log and "Exception Type" not in log, "guest error")
    direct32 = re.findall(r"^native: PE32 ring3 pid=(\d+) imports=3 calls=(\d+)\r?$", log, re.M)
    require(len(direct32) == (1 if portrait else 2) and marker not in log, "wrong Win32 count")
    for pid, calls in direct32:
        require(int(calls) >= 3 and f"native: Windows ring3 pid={pid} calls={calls} exit=27 " in log,
                "Win32 did not complete through the native dispatcher")
    print("COMPAT_ORBIMG_PE_CONSOLE_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--phone", action="store_true", help="480x1040 guest with touch input")
    parser.add_argument("--native-linux", action="store_true",
                        help="run the local Linux program directly in ring 3")
    parser.add_argument("--native-files", action="store_true",
                        help="run Linux and Windows x64 files directly in ring 3")
    parser.add_argument("--import-files", action="store_true",
                        help="use the prepared Linux file and import PE32+ in the guest")
    parser.add_argument("--reject-sources", action="store_true",
                        help="also test explicitly seeded old Linux files before a valid launch")
    parser.add_argument("--require-image", action="store_true",
                        help="require test-kit ORBIMG admission records for every launch")
    args = parser.parse_args()
    if args.require_image and not (args.native_linux or args.native_files or args.import_files):
        parser.error("--require-image requires a direct launch test")
    both = args.native_files or args.import_files
    run(args, lambda *ctx: exercise(*ctx, portrait=args.phone, direct=args.native_linux or both,
                                     win64=both, imported=args.import_files, require_image=args.require_image,
                                     reject_sources=args.reject_sources),
        cpus=2, portrait=args.phone, seed="seed-compat-reject" if args.reject_sources else "seed-compat")
