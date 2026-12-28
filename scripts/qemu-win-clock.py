"""Check a real Windows clock probe on a fresh offline Orbita test disk."""
from pathlib import Path
import re
import runpy

from gui_fixture import actions, arguments, gui, run

check_native = runpy.run_path(str(Path(__file__).with_name("qemu-compat-upstream.py")))["check_native"]


def verify(log, cases, x86):
    if log.count("UEFI entry reached") != 1 or any(item in log for item in gui["GUEST_FAILURES"]):
        raise RuntimeError("guest boot failed")
    records = check_native(log, cases, "Windows")
    if any(n != 13 for _, n, *_ in records):
        raise RuntimeError(f"wrong number of clock probe calls {records!r}")
    pe32 = re.findall(r"^native: PE32 ring3 pid=(\d+) imports=10 calls=(\d+)\r?$", log, re.M)
    expected = [(str(pid), str(n)) for pid, n, *_ in records] if x86 else []
    if pe32 != expected or log.count("native: PE32 ring3") != len(expected):
        raise RuntimeError(f"unexpected PE32 clock records {pe32!r}")
    return records


def exercise(qmp, out, root, verifier, *, x86, imported):
    serial = root / "serial.log"
    key, command, capture, persisted = actions(qmp, out, root, verifier, "clock")
    gui["wait_ready"](serial, "software", 120)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    if x86:
        cases = [("short", "compat run clock32.exe", 0)]
    else:
        image = "clock.orbimg" if imported else "clock.exe"
        cases = [("direct", f"./{image}", 0), ("reviewed", f"compat run {image}", 0)]
    for label, line, _ in cases:
        command(f"{line} > {label}")
        gui["wait_for_gui_cycles"](serial, 2)
        actual = persisted(label)
        if actual != b"CLOCK_OK\n":
            capture("failed-" + label)
            raise RuntimeError(f"{line} produced {actual[:90]!r}")
        print(line, repr(actual), flush=True)
        command(line)
        capture(label)
    print(verify(serial.read_text(errors="replace"), cases, x86), flush=True)
    print("WINDOWS_NATIVE_CLOCK_PASS", flush=True)


def main():
    parser = arguments(__doc__)
    parser.add_argument("--fixture", type=Path, required=True)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--x86", action="store_true")
    modes.add_argument("--import-files", action="store_true")
    args = parser.parse_args()
    inputs = args.fixture.resolve()
    exe = inputs / ("clock32.exe" if args.x86 else "clock.exe")
    if exe.is_symlink() or not exe.is_file() or not 0 < exe.stat().st_size <= 1_048_576:
        parser.error("expected the local clock probe from fixtures/windows-clock/build.py")
    kind = "seed-clock32" if args.x86 else ("import-clock" if args.import_files else "seed-clock")
    run(args, lambda *ctx: exercise(*ctx, x86=args.x86, imported=args.import_files),
        cpus=2, seed=f"{kind}={inputs}")


if __name__ == "__main__":
    main()
