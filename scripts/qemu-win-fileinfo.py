"""Exercise finfo.exe inside a fresh Orbita desktop. Run from the repository root."""
from pathlib import Path
import runpy
import sys

SCRIPTS = Path.cwd() / "scripts"
sys.path.insert(0, str(SCRIPTS))
from gui_fixture import actions, arguments, gui, run

check_native = runpy.run_path(str(SCRIPTS / "qemu-compat-upstream.py"))["check_native"]


def exercise(qmp, out, root, verifier, *, imported):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "finfo")
    gui["wait_ready"](serial, "software", 120)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)

    def command(line):
        def send(*codes, hold):
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](line, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 2)

    image = "finfo.orbimg" if imported else "finfo.exe"
    cases = [("found", f"compat run --input source.txt {image}", 0),
             ("denied", f"compat run {image}", 5)]
    for label, cmd, code in cases:
        command(f"{cmd} > {label}")
        expected = b"FILEINFO_OK\n" if code == 0 else b"FILEINFO_DENIED\n"
        actual = persisted(label)
        if actual != expected:
            capture("failed-" + label)
            raise RuntimeError(f"{cmd}: unexpected output {actual[:90]!r}")
        print(cmd, repr(actual), flush=True)
        command(cmd)
        capture(label)
    log = serial.read_text(errors="replace")
    if log.count("UEFI entry reached") != 1 or any(x in log for x in gui["GUEST_FAILURES"]):
        raise RuntimeError("guest boot failed")
    print(check_native(log, cases, "Windows"), flush=True)
    print("WIN64_FILEINFO_PROBE_PASS", flush=True)


def main():
    parser = arguments(__doc__)
    parser.add_argument("--fixture", type=Path, required=True)
    parser.add_argument("--import-files", action="store_true")
    args = parser.parse_args()
    inputs = args.fixture.resolve()
    for name, expected in [("source.txt", b"Orbita\n"), ("hidden.txt", b"Hidden\n")]:
        if (inputs / name).is_symlink() or (inputs / name).read_bytes() != expected:
            parser.error(f"unexpected test document {name}")
    exe = inputs / "finfo.exe"
    if exe.is_symlink() or not exe.is_file() or not 0 < exe.stat().st_size <= 1_048_576:
        parser.error("expected a local probe built by build.py")
    mode = "import" if args.import_files else "seed"
    run(args, lambda *ctx: exercise(*ctx, imported=args.import_files), cpus=2,
        seed=f"{mode}-finfo={inputs}")


if __name__ == "__main__":
    main()
