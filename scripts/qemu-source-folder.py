#!/usr/bin/env python3
"""Run the raw orb-folder client with one revocable home grant on a fresh OrbitaFS disk.

Use --program /path/to/orb-folder (the pinned PIE built from fixtures/elf/orb-folder.c,
without import) and the independent weston-simple-damage.orbimg for --system.
Use the same --pkg as qemu-source-window.py. The first command starts the original
file. Run --mode close and --mode revoke on separate boots. Add --renderer to
pass an argument and draw through the existing child-process path. Use --files
instead to cancel a selection and then launch via the two real Files menus.
"""
from hashlib import sha256
import json
from pathlib import Path
import re
import runpy
import subprocess
import tempfile
import time

from gui_fixture import actions, arguments, gui, move_pointer, run, touch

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


OFFER = "desktop: files folder offered"
ACTIVATION = "desktop: files source"
TERMINAL = ("desktop: builtin terminal", "shell-clock:")


def no_launch(log, offers):
    """A cancelled popup and a fresh right click cannot start or prime a client."""
    forbidden = ("native:", "source-", "desktop: load wayland", "linux: Wayland", ACTIVATION, *TERMINAL)
    if (log.count("UEFI entry reached") != 1 or any(tag in log for tag in FOLDER["BAD"])
            or any(line.startswith(forbidden) for line in log.splitlines())
            or log.count(OFFER) != offers or log.splitlines().count(OFFER) != offers):
        raise ValueError("unexpected reader, terminal or folder offer before confirmation")


def from_files(qmp, serial, key, capture):
    """Select with the pointer, use the native popup's keyboard navigation."""
    gui["wait_ready"](serial, "software", 180)
    move_pointer(qmp, 1770, 120)
    key("ctrl", "shift", "n")
    gui["wait_for_gui_cycles"](serial, 2)

    def context(tile):
        move_pointer(qmp, *tile)
        for down in (True, False):
            qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="right", down=down))])
            time.sleep(.18)
        gui["wait_for_gui_cycles"](serial, 1)
        # Do not let a stationary cursor select a different item.
        move_pointer(qmp, 1770, 120)

    def select(name):
        key("ctrl", "f")
        key("ctrl", "a")
        for char in name:
            key("minus" if char == "-" else char)
        tile = WINDOW["selected_tile"](capture("files-" + name))
        context(tile)
        return tile

    for attempt in (1, 2):
        select(PROGRAM)
        key("home")
        key("down")
        key("ret")
        gui["wait_for_gui_cycles"](serial, 2)
        no_launch(serial.read_text(errors="replace"), attempt - 1)
        tile = select("grant")
        capture("files-cancel" if attempt == 1 else "files-confirm")
        if attempt == 1:
            no_launch(serial.read_text(errors="replace"), 1)
            key("esc")
            gui["wait_for_gui_cycles"](serial, 2)
            # After dismissal a right click on the same folder has to be
            # the ordinary directory menu. It must not produce another offer.
            context(tile)
            capture("files-after-cancel")
            no_launch(serial.read_text(errors="replace"), 1)
            key("esc")
            gui["wait_for_gui_cycles"](serial, 2)
    before = serial.read_text(errors="replace")
    no_launch(before, 2)
    key("end")
    key("ret")
    return before


def files_admission(log, row, counts):
    events = [line for line in log.splitlines() if line.startswith(ACTIVATION)]
    event = re.fullmatch(r"desktop: files source queued pid=([1-9]\d*) request_us=([1-9]\d*)",
                         events[0]) if len(events) == 1 else None
    if (not event or log.count(ACTIVATION) != 1 or int(event[1]) != row["pid"]
            or int(event[2]) > counts["source_begin_us"]):
        raise ValueError("wrong Files activation, job or reader clock")
    at = log.index(events[0])
    if (log.splitlines().count(OFFER) != 2 or log.count(OFFER) != 2
            or log.rindex(OFFER) >= log.index("desktop: load wayland")
            or at <= log.index("source-window: pid=") or at >= log.index("linux: Wayland mapped ")
            or "source-disk: pid=" in log and at <= log.index("source-disk: pid=")):
        raise ValueError("folder menus or source verification out of order")
    # The revoke probe may use a terminal only after both client updates.
    stop = log.rindex(FOLDER["UPDATE"]) if row["mode"] == "revoke" else len(log)
    if any(tag in log[:stop] for tag in TERMINAL):
        raise ValueError("unexpected terminal or shell in Files launch")
    row.update(launch_via="files", folder_offers=2, activation_us=int(event[2]))


def metrics(log, *, mode, cpus, renderer, embedded, reader_profile, batched, files_gesture=False):
    """Bind the reader and verified modules to the actual private folder job."""
    if ((not files_gesture and (ACTIVATION in log or OFFER in log))
            or (files_gesture and renderer) or "linux: Wayland file " in log
            or embedded and "packages: read on demand " in log):
        raise ValueError("unexpected file activation or package read")
    row = FOLDER["check"](log, mode, cpus, renderer=renderer)
    pid, counts = WINDOW["admission"](log, size=CLIENT[0], metadata=781, embedded=embedded,
                                      reader_profile=reader_profile, batched=batched)
    if pid != row["pid"]:
        raise ValueError("accepted image and actual folder client belong to different jobs")
    if files_gesture:
        files_admission(log, row, counts)
    else:
        row["first_command"] = True
    row.update(program=PROGRAM, program_bytes=CLIENT[0], program_sha256=CLIENT[1],
               reader_profile=reader_profile, **counts)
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


def exercise(qmp, out, root, verifier, *, files, mode, cpus, renderer, embedded, reader_profile,
             batched, files_gesture=False):
    key, _, capture, persisted = actions(qmp, out, root, verifier, "source")
    if files_gesture:
        serial = root / "serial.log"
        before = from_files(qmp, serial, key, capture)

        def command(line):
            def send(*codes, hold):
                if codes == (";",):
                    codes = ("semicolon",)
                qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes], **{"hold-time": hold})
            gui["type_console_text"](line, send)
            key("ret")
            gui["wait_for_gui_cycles"](serial, 1, timeout=120)
    else:
        command, capture, persisted, serial, before = PLAN["authorize"](
            qmp, out, root, verifier, check_renamed=False, first_command=True)
        suffix = " --renderer" if renderer else ""
        command(f"bg --window-home /home/user/grant ./{PROGRAM}{suffix}")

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
                     reader_profile=reader_profile, batched=batched, files_gesture=files_gesture)
    if files_gesture:
        result["cancelled_before_launch"] = True
    result.update(stages=stages, system_sha256=WINDOW["system_proof"](root, verifier, files))
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ORBITA_SOURCE_FOLDER_PASS", json.dumps(result), flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--program", type=Path, required=True, help="original orb-folder executable")
    parser.add_argument("--system", type=Path, required=True, help="pinned native weston-simple-damage.orbimg")
    parser.add_argument("--mode", choices=FOLDER["STATUS"], default="close")
    parser.add_argument("--cpus", type=int, choices=(1, 2, 4), default=1)
    launch = parser.add_mutually_exclusive_group()
    launch.add_argument("--renderer", action="store_true", help="pass --renderer to the unmodified client")
    launch.add_argument("--files", action="store_true", help="cancel once, then explicitly grant the folder in Files")
    parser.add_argument("--embedded", action="store_true", help="expect the embedded reader")
    parser.add_argument("--batched", action="store_true", help="require test-source-disk counters")
    PLAN["reader_arguments"](parser)
    args = parser.parse_args()
    inspect(args.pkg, embedded=args.embedded)
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp).resolve()
        files = fixture(directory, args.program, args.system)
        run(args, lambda *a: exercise(*a, files=files, mode=args.mode, cpus=args.cpus,
                                      renderer=args.renderer, embedded=args.embedded, files_gesture=args.files,
                                      reader_profile=args.reader_profile, batched=args.batched),
            seed="seed-source-folder=" + str(directory), cpus=args.cpus, memory_mib=1536)
