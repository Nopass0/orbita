#!/usr/bin/env python3
"""Opt-in internet test. Downloads upstream modules from inside Orbita."""
import argparse
from pathlib import Path
import runpy
import subprocess
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))
KEYS = {
    **ui["KEYS"], "-": ("minus",), "'": ("apostrophe",), '"': ("shift", "apostrophe"),
}


def exercise(qmp, serial, out, catalog, sources=False):
    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.14)

    def wait(marker, offset=0, timeout=60):
        log = ui["wait_for"](serial, timeout, lambda s: marker in s[offset:], marker)
        assert log.count("UEFI entry reached") == 1 and "panic" not in log.lower()
        assert "exit=139" not in log
        return log[offset:]

    def command(text, background=False):
        offset = len(ui["read_serial"](serial))
        for char in text:
            keys(*KEYS.get(char, (char,)))
        keys("ret")
        marker = "desktop job browser exit=" if background else "[app] exit ring3 code="
        result = wait(marker, offset, 240)
        print(text, [line for line in result.splitlines() if "[app]" in line], flush=True)
        assert marker + "0" in result, result[-1600:]
        time.sleep(.6)
        return result

    wait("gui timings backend=gop")
    keys("ctrl", "alt", "t")
    wait("desktop: builtin terminal opened window=")
    time.sleep(1)
    if sources:
        assert command("ports source all", True).count("verified 4 files") == 5
        assert command("ports verify all").count("verified 4 files") == 5
        qmp.call("screendump", filename=str((out / "sources.ppm").resolve()))
    mode = " --offline" if sources else ""
    assert "QuickJS tests passed" in command("ports build node-libs" + mode, True)
    assert "QuickJS tests passed" in command("ports test node-libs")
    result = command("""js --node-libs -e 'require("querystring").parse("ok=42").ok'""")
    assert "[app] 42" in result
    qmp.call("screendump", filename=str((out / "node-libs.ppm").resolve()))
    if catalog:
        assert "/home/user/ports/v8" in command("ports --wait check v8")
        result = command("ports get all", True)
        for project in ("node", "bun", "servo", "v8", "chromium"):
            assert f"/home/user/ports/{project}" in result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--sources", action="store_true", help="verify five pinned source sets and build offline")
    parser.add_argument("--catalog", action="store_true", help="also fetch all ten project files")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        try:
            exercise(ui["Qmp"](proc.stdout, proc.stdin), args.serial, args.output, args.catalog, args.sources)
        finally:
            proc.terminate()


if __name__ == "__main__":
    main()
