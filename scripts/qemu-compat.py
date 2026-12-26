#!/usr/bin/env python3
"""Check two local console programs on an isolated disposable Orbita disk.

The files are built from tests/examples without foreign libraries. By default the guest
interprets them as data. --native-linux uses the trusted local ELF in ring 3. QEMU receives no network or external media.
"""
from pathlib import Path
import runpy

from gui_fixture import actions, arguments, changed, gui, run, touch


def require(value, detail):
    if not value:
        raise RuntimeError(detail)


def exercise(qmp, out, root, verifier, *, portrait, direct=False):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "compat")

    def command(line):
        def send(*codes, hold):
            if codes == (";",):
                codes = ("semicolon",)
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
    if direct:
        # The trusted local x86-64 fixture runs under Orbita in ring 3.
        # Neither the interpreter nor a manually installed loader is used.
        command("./hello.elf > direct; pwd")
        transcript = persisted("direct")
        command("cat direct")
        capture("direct")
        require(transcript == b"Hello from Linux\n",
                f"missing direct ELF output: {transcript[:200]!r}")
        # hello.elf deliberately invokes exit(23) after its last write.
        log = serial.read_text(errors="replace")
        require(log.count("UEFI entry reached") == 1 and "PANIC:" not in log
                and "pkg install finished" not in log and "app elf exited with code 23" in log,
                "missing a clean boot-pinned ABI application exit")
        print("ORBITA_LINUX_DIRECT_PASS", flush=True)
        return
    command("compat inspect hello.exe > report")
    report = persisted("report")
    require(b"PE32+" in report and b"signature unverified" in report
            and b"GetStdHandle" in report and b"Hello from" not in report,
            "unexpected PE inspection")
    # Run a compound script inline. A standalone ">" can use a worker,
    # whose first dispatch must happen only after the review below.
    command("compat run hello.elf > linux; pwd")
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
    require(marker not in serial.read_text(errors="replace"),
            "review dispatched a worker before confirmation")
    approve()
    result = capture("result")
    require(difference(review, result, area) > 0.02, "program transcript missing")
    require(marker in serial.read_text(errors="replace"), "worker was not dispatched")
    if not portrait:
        key("ctrl", "w")
        gui["wait_for_gui_cycles"](serial, 2)
        command("compat run hello.elf")
        command("compat run hello.exe")
        command("compat run hello32.exe")
        done = capture("interactive")
        require(difference(start, done, (474, 186, 1280, 851)) > 0.005,
                "interactive terminal output did not change")
    log = serial.read_text(errors="replace")
    require(log.count("UEFI entry reached") == 1, "unexpected reboot")
    require("PANIC:" not in log and "Exception Type" not in log, "guest error")
    print("COMPAT_ELF_PE_CONSOLE_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--phone", action="store_true", help="480x1040 guest with touch input")
    parser.add_argument("--native-linux", action="store_true",
                        help="run the trusted local ELF using the system ABI handler")
    args = parser.parse_args()
    run(args, lambda *ctx: exercise(*ctx, portrait=args.phone, direct=args.native_linux),
        cpus=2, portrait=args.phone, seed="seed-compat")
