"""Test a freshly built, offline PE32+ static TLS program through both launch routes."""
from hashlib import sha256
from pathlib import Path
import runpy
import sys

SCRIPTS = Path.cwd() / "scripts"
sys.path.insert(0, str(SCRIPTS))
from gui_fixture import actions, arguments, gui, run

EXPECTED = "8d10b00c9987d3577afef837a18e862bfdad8fe732af5f626fc0127681cbbf52"
check_native = runpy.run_path(str(SCRIPTS / "qemu-compat-upstream.py"))["check_native"]


def exercise(qmp, out, root, verifier, *, imported):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "tls")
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

    image = "tls.orbimg" if imported else "tls.exe"
    cases = [("direct", f"./{image}", 0), ("reviewed", f"compat run {image}", 0)]
    for label, cmd, _ in cases:
        command(f"{cmd} > {label}")
        actual = persisted(label)
        if actual != b"STATIC_TLS_OK\n":
            capture("failed-" + label)
            raise RuntimeError(f"{cmd} unexpected output {actual[:90]!r}")
        print(cmd, repr(actual), flush=True)
        command(cmd)
        capture(label)
    log = serial.read_text(errors="replace")
    if log.count("UEFI entry reached") != 1 or any(x in log for x in gui["GUEST_FAILURES"]):
        raise RuntimeError("guest boot failed")
    print(check_native(log, cases, "Windows"), flush=True)
    print("WIN64_STATIC_TLS_PASS", flush=True)


def main():
    parser = arguments(__doc__)
    parser.add_argument("--fixture", type=Path, required=True)
    parser.add_argument("--import-files", action="store_true")
    args = parser.parse_args()
    inputs = args.fixture.resolve()
    exe = inputs / "tls.exe"
    if exe.is_symlink() or not exe.is_file() or exe.stat().st_size != 4096:
        parser.error("expected a local test file built by scripts/fixtures/windows-tls/build.py")
    if sha256(exe.read_bytes()).hexdigest() != EXPECTED:
        parser.error("input differs from the reviewed probe")
    mode = "import" if args.import_files else "seed"
    run(args, lambda *ctx: exercise(*ctx, imported=args.import_files), cpus=2,
        seed=f"{mode}-wintls={inputs}")


if __name__ == "__main__":
    main()
