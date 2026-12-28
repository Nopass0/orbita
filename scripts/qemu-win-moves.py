#!/usr/bin/env python3
"""Check Win64 file moves in a real Linux / Windows / shell exchange.

Use a fresh disk from fixtures/desktop-files/build.py --raw-pe --search --move.
The PE tests the four MoveFile API calls, errors on a busy and existing target
and both retired names. The shell reads its published result from OrbitaFS.
"""
import json
from pathlib import Path
import runpy
import subprocess

from gui_fixture import arguments, run
from orbita_disk import create

desktop = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-files.py")))


def exercise(qmp, out, root, verifier, **options):
    desktop["exercise"](qmp, out, root, verifier, search=True, **options)
    report = out / "desktop-files.json"
    results = json.loads(report.read_text())
    # The PE makes 23 search and I/O calls, 10 move and lock calls,
    # then 2 failed OPEN_EXISTING attempts and 2 GetLastError calls.
    if results["Windows"]["calls"] != 37:
        raise AssertionError("expected the full Win64 search, move and error checks")
    for name in ("winpart", "winready"):
        check = subprocess.run([verifier, "read", root / "disk.img", f"/home/user/{name}"],
                               capture_output=True, timeout=6)
        if check.returncode != 3 or check.stdout:
            raise AssertionError(f"expected {name} to be absent on the home disk")
    results["Windows"]["move_checked"] = True
    report.write_text(json.dumps(results, indent=2) + "\n")
    print("Verified Win64 file moves, lock handling and replacement on OrbitaFS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--stack-profile", choices=("eager", "demand"),
                        help="also verify the stack profile on a --stack-probe disk")
    args = parser.parse_args()
    source, size = desktop["inspect"](args.pkg, raw_pe=True)
    checks = dict(windows=source, pe_bytes=size)
    if args.stack_profile:
        checks["stack_profile"] = args.stack_profile
    run(args, lambda *ctx: exercise(*ctx, **checks),
        seed=lambda disk: create(disk, 8), cpus=1, memory_mib=1536)
