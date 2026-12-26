#!/usr/bin/env python3
"""Run the Linux x64 CLI on a disposable disk, with no network or user account.

The input package disk contains the original program at /pkg/codex-linux. See
docs/abi-and-apps.md. The test runs --version, --help and optionally features list. It reads
the exact bytes saved by shell redirection from the guest's data disk.
"""
import re
from gui_fixture import actions, arguments, gui, run


def exercise(qmp, out, root, verifier, *, name, features):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "codex")

    def command(text):
        def send(*codes, hold):
            if codes == ("|",):
                codes = ("shift", "backslash")
            elif codes == (";",):
                codes = ("semicolon",)
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](text, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1, timeout=160)

    gui["wait_ready"](serial, "software", 300)
    before = serial.read_text(errors="replace")
    if "/pkg/elf.orbpkg" in before or "app elf exited" in before:
        raise RuntimeError("expected a disk with no userspace ABI handler")
    key("ctrl", "alt", "t")
    capture("terminal")
    command(f"/pkg/{name} --version > version; pwd")
    version = persisted("version")
    command("cat version")
    capture("version")
    if not re.fullmatch(rb"codex-cli [0-9]+\.[0-9]+\.[0-9]+\r?\n", version):
        raise RuntimeError(f"expected a released Codex CLI version, got {version[:160]!r}")
    print("version", version.decode().strip(), flush=True)
    command(f"/pkg/{name} --help > help; pwd")
    usage = persisted("help")
    if b"Usage: codex" not in usage or b"--version" not in usage or b"--help" not in usage:
        raise RuntimeError(f"missing CLI usage, got {usage[:160]!r}")
    command("cat help | head 8 > preview; pwd")
    top = persisted("preview")
    if top.splitlines() != usage.splitlines()[:8]:
        raise RuntimeError(f"unexpected preview {top[:160]!r}")
    command("cat preview")
    capture("help")
    labels = ["version", "help"]
    if features:
        command(f"/pkg/{name} features list > features; pwd")
        listing = persisted("features")
        (out / "features.txt").write_bytes(listing)
        names = {line.split()[0] for line in listing.splitlines() if line.strip()}
        if not {b"shell_tool", b"unified_exec", b"multi_agent"}.issubset(names):
            raise RuntimeError(f"unexpected feature listing {listing[:180]!r}")
        command("cat features | head 6")
        capture("features")
        labels.append("features")
    log = serial.read_text(errors="replace")
    records = re.findall(r"native: Linux ring3 pid=(\d+) calls=(\d+) exit=(\d+) "
                         r"load_ms=(\d+) run_ms=(\d+) peak_threads=(\d+) unknown=(\d+)", log)
    if (log.count("UEFI entry reached") != 1 or len(records) != len(labels)
            or len({r[0] for r in records}) != len(labels)
            or any(int(r[6]) for r in records[:2])
            or any(r[2] != "0" or int(r[5]) < 2 for r in records)
            or any(s in log for s in ("PANIC:", "Exception Type", "desktop: load elf",
                                      "app elf exited", "[app] elf:", "unowned frame",
                                      "could not create PATH aliases"))):
        raise RuntimeError(f"invalid process results {records!r}")
    for label, (pid, calls, status, load, run_ms, threads, unknown) in zip(labels, records):
        print(f"{label} pid={pid} calls={calls} exit={status} load_ms={load} run_ms={run_ms}"
              f" peak_threads={threads} unknown={unknown}")
    (out / "version.txt").write_bytes(version)
    (out / "help.txt").write_bytes(usage)
    print("ORBITA_CODEX_CONSOLE_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--short-name", action="store_true", help="use the short FAT name /pkg/codex")
    parser.add_argument("--features-list", action="store_true", help="also load CLI configuration and list features")
    opts = parser.parse_args()
    name = "codex" if opts.short_name else "codex-linux"
    run(opts, lambda *ctx: exercise(*ctx, name=name, features=opts.features_list), cpus=1, memory_mib=3072)
