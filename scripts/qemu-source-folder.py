#!/usr/bin/env python3
"""Run the raw orb-folder client with one revocable home grant on a fresh OrbitaFS disk.

Use --program /path/to/orb-folder (the pinned PIE built from fixtures/elf/orb-folder.c,
without import) and the independent weston-simple-damage.orbimg for --system.
Use the same --pkg as qemu-source-window.py. The first command starts the original
file. Run --mode close and --mode revoke on separate boots. Add --renderer to
pass an argument and draw through the existing child-process path.
"""
from hashlib import sha256
import json
from pathlib import Path
import runpy
import subprocess
import tempfile
import time

from gui_fixture import actions, arguments, gui, run, touch

HERE = Path(__file__).resolve().parent
FOLDER = runpy.run_path(str(HERE / "qemu-wayland-folder.py"))
WINDOW = runpy.run_path(str(HERE / "qemu-source-window.py"))
PLAN = WINDOW["PLAN"]
PROGRAM = FOLDER["PROGRAM"]
CLIENT = (36296, "030d79b9c29f1a75174bbaae93083a7b8fa297e618236a36db966ff8d1a49e40")


def fixture(root, program, system):
    """Only the exact original, four independently verified components and two data files."""
    files = WINDOW["fixture"](root, program, system, "normal", client=CLIENT)
    for name, data in (("seed", FOLDER["SEED"]), ("outer", FOLDER["OUTER"])):
        with (root / name).open("xb") as stream:
            stream.write(data)
    return files


def inspect(pkg, *, embedded):
    PLAN["inspect"](pkg, embedded=embedded)
    allowed = {b"::/pkg/fixture-mode.orbimg"}
    if not embedded:
        allowed.add(b"::/pkg/source-reader.orbimg")
    entries = subprocess.check_output(["mdir", "-i", pkg, "-b", "::/pkg"]).splitlines()
    if len(entries) != len(allowed) or set(entries) != allowed:
        raise ValueError("unexpected files on the package medium")


def metrics(log, *, mode, cpus, renderer, embedded, reader_profile, batched):
    """Bind the reader and verified modules to the actual private folder job."""
    if ("desktop: files source " in log or "linux: Wayland file " in log
            or embedded and "packages: read on demand " in log):
        raise ValueError("unexpected file activation or package read")
    row = FOLDER["check"](log, mode, cpus, renderer=renderer)
    pid, counts = WINDOW["admission"](log, size=CLIENT[0], metadata=781, embedded=embedded,
                                      reader_profile=reader_profile, batched=batched)
    if pid != row["pid"]:
        raise ValueError("accepted image and actual folder client belong to different jobs")
    row.update(program=PROGRAM, program_bytes=CLIENT[0], program_sha256=CLIENT[1],
               first_command=True, reader_profile=reader_profile, **counts)
    return row


def verify_final(persisted, mode, program):
    """Observe the same data after a clean close or after replacing the granted directory."""
    if mode not in FOLDER["STATUS"]:
        raise ValueError("unknown folder mode")
    saved = "grant" if mode == "close" else "prior"
    for name, expected in (
        (PROGRAM, program), ("outer", FOLDER["OUTER"]),
        (saved + "/seed", FOLDER["SEED"]), (saved + "/turns", FOLDER["DATA"][-1]),
    ):
        persisted(name, expected)
    if mode == "revoke":
        persisted("grant/turns", FOLDER["FRESH"])


def exercise(qmp, out, root, verifier, *, files, mode, cpus, renderer, embedded, reader_profile, batched):
    command, capture, persisted, serial, before = PLAN["authorize"](
        qmp, out, root, verifier, check_renamed=False, first_command=True)
    key, _, _, _ = actions(qmp, out, root, verifier, "source")

    def wait(marker, count=1):
        deadline = time.monotonic() + 150
        while time.monotonic() < deadline:
            log = serial.read_text(errors="replace")
            if any(word in log for word in FOLDER["BAD"]) or (marker != FOLDER["EXIT"] and FOLDER["EXIT"] in log):
                break
            if log.count(marker) >= count:
                return
            time.sleep(.2)
        raise RuntimeError(f"missing {marker} #{count} or early exit, see serial.log")

    # The inputs were ordinary files on this volume at boot. No setup shell
    # line, executable lookup or initial denial probe precedes the command.
    suffix = " --renderer" if renderer else ""
    command(f"bg --window-home /home/user/grant ./{PROGRAM}{suffix}")
    wait(FOLDER["OPENED"])
    stages = []
    colors = FOLDER["PEER_COLORS"] if renderer else FOLDER["COLORS"]
    for i, (color, expected) in enumerate(zip(colors, FOLDER["DATA"], strict=True)):
        if i:
            wait(FOLDER["UPDATE"], i)
        contents = persisted("grant/turns", expected)
        (out / f"stage-{i}.txt").write_bytes(contents)
        for _ in range(3):
            ratio = FOLDER["coverage"](capture(f"stage-{i}"), color)
            if .75 <= ratio <= 1.2:
                break
        else:
            raise RuntimeError(f"wrong panel color at stage {i}")
        stages.append(dict(bytes=len(contents), panel_ratio=round(ratio, 4),
                           sha256=sha256(contents).hexdigest()))
        if i < 2 or mode == "close":
            touch(qmp, 960, 540)
    if mode == "revoke":
        key("ctrl", "alt", "t")
        gui["wait_for_gui_cycles"](serial, 2)
        command("mv grant prior; mkdir grant; echo fresh > grant/turns")
    wait(FOLDER["EXIT"])
    gui["wait_for_gui_cycles"](serial, 2)
    verify_final(persisted, mode, files["old"])
    capture(mode)
    log = serial.read_text(errors="replace")
    if not log.startswith(before):
        raise ValueError("folder test crossed a boot")
    result = metrics(log, mode=mode, cpus=cpus, renderer=renderer, embedded=embedded,
                     reader_profile=reader_profile, batched=batched)
    result.update(stages=stages, system_sha256=WINDOW["system_proof"](root, verifier, files))
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ORBITA_SOURCE_FOLDER_PASS", json.dumps(result), flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--program", type=Path, required=True, help="original orb-folder executable")
    parser.add_argument("--system", type=Path, required=True, help="pinned native weston-simple-damage.orbimg")
    parser.add_argument("--mode", choices=FOLDER["STATUS"], default="close")
    parser.add_argument("--cpus", type=int, choices=(1, 2, 4), default=1)
    parser.add_argument("--renderer", action="store_true", help="pass --renderer to the unmodified client")
    parser.add_argument("--embedded", action="store_true", help="expect the embedded reader")
    parser.add_argument("--batched", action="store_true", help="require test-source-disk counters")
    PLAN["reader_arguments"](parser)
    args = parser.parse_args()
    inspect(args.pkg, embedded=args.embedded)
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp).resolve()
        files = fixture(directory, args.program, args.system)
        run(args, lambda *a: exercise(*a, files=files, mode=args.mode, cpus=args.cpus,
                                      renderer=args.renderer, embedded=args.embedded,
                                      reader_profile=args.reader_profile, batched=args.batched),
            seed="seed-source-folder=" + str(directory), cpus=args.cpus, memory_mib=1536)
