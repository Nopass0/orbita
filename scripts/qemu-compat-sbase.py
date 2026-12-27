#!/usr/bin/env python3
"""Run two builds of sbase echo in a fresh, offline Orbita guest.

Pass a newly generated --fixtures directory from build-compat-sbase.py.
Only the Orbita user process executes the utility. Require six native launches.
"""
from pathlib import Path
import re

from gui_fixture import actions, arguments, gui, run


def launches(log):
    """Three independent, directly executed commands per ABI."""
    if "compat offloaded" in log or "native: PE32 ring3" in log:
        raise RuntimeError("unexpected execution path")
    records = re.findall(r"^native: (Linux|Windows) ring3 pid=(\d+) calls=(\d+) exit=(\d+) "
                         r"load_ms=(\d+) run_ms=(\d+) peak_threads=(\d+) unknown=(\d+)\r?$", log, re.M)
    if ([e[0] for e in records] != ["Linux"]*3 + ["Windows"]*3
            or len({e[1] for e in records}) != 6
            or any(not int(pid) or not int(calls) or status != "0" or unknown != "0"
                   for _, pid, calls, status, _, _, _, unknown in records)):
        raise RuntimeError(f"unexpected sbase process records {records!r}")
    return records


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "sbase")
    gui["wait_ready"](serial, "software", 120)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)

    def command(line):
        def send(*codes, hold):
            special = {"$": ("shift", "4"), "?": ("shift", "slash")}
            if len(codes) == 1:
                codes = special.get(codes[0], codes)
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](line, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1)

    errors = []
    for label, ext, newline in [("linux", "orbimg", b"\n"), ("windows", "exe", b"\r\n")]:
        program = f"compat run echo.{ext}"
        command(f"{program} {label} console > {label}")
        data = persisted(label)
        if data != label.encode() + b" console" + newline:
            errors.append(f"{label} output: {data[:128]!r}")
        command(f"{program} -n two words > {ext}")
        data = persisted(ext)
        if data != b"two words":
            errors.append(f"{label} -n output: {data[:128]!r}")
        command(f"{program} hello from {label}")
        gui["wait_for_gui_cycles"](serial, 2)
        command(f"echo $? > status{ext}")
        data = persisted("status" + ext)
        if data.strip() != b"0":
            errors.append(f"{label} status: {data[:128]!r}")
        capture(label)
    command("cat linux windows")
    capture("output")
    log = serial.read_text(errors="replace")
    if log.count("UEFI entry reached") != 1 or "PANIC:" in log or "Exception Type" in log:
        errors.append("guest boot error")
    for profile, pid, calls, _, load, elapsed, _, _ in launches(log):
        print(f"{profile} pid={pid} calls={calls} load_ms={load} run_ms={elapsed}", flush=True)
    if errors:
        raise RuntimeError("\n".join(errors))
    print("SBASE_LINUX_AND_WINDOWS_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--fixtures", required=True, help="local sbase output directory")
    args = parser.parse_args()
    fixtures = Path(args.fixtures).resolve(strict=True)
    run(args, exercise, cpus=2, seed=f"seed-sbase={fixtures}")
