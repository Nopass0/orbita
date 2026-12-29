#!/usr/bin/env python3
"""Check the offline Telegram desktop and the selected folder on a fresh OrbitaFS disk."""
import json
from pathlib import Path
import re
import runpy
import subprocess
import time

from gui_fixture import actions, arguments, gui, run
from orbita_disk import create
import elf_telegram as telegram

HELPER = runpy.run_path(str(Path(__file__).with_name("qemu-native-app.py")))
DATA = "orbdata/.local/share/TelegramDesktop/"


def check(log):
    demand = telegram.DEMAND_TAG in log
    telegram.check_direct_source(log, True, demand)
    required = telegram.native_checks(demand=demand)
    if (not all(tag in log for tag in required) or log.count("UEFI entry reached") != 1
            or any(tag in log for tag in ("PANIC:", "kernel fault", "Exception Type", "network=tcp",
                                           "desktop: launcher granted telegram", "TG1 TCP once"))):
        raise ValueError("expected one clean offline Telegram session")
    load = re.findall(r"^desktop: load telegram pid=(\d+) ", log, re.M)
    mounted = re.findall(r"^desktop: native window opened telegram pid=(\d+) ", log, re.M)
    job = re.findall(r"^desktop job telegram exit=(-?\d+) slices=\d+ pid=(\d+)(?: |$)", log, re.M)
    if len(load) != 1 or load != mounted or job != [("0", load[0])]:
        raise ValueError("expected exactly one launch, window and clean shutdown")
    result = {"pid": int(load[0]), "demand": demand, "exit": 0, "network": "offline"}
    for stage in ["first", "stop"]:
        rows = re.findall(r"^linux: Telegram " + stage + r" elapsed_ms=(\d+) calls=(\d+) timers=\d+ "
                          r"enosys=(\d+) clients=(\d+) protocol_errors=(\d+) frames=(\d+)", log, re.M)
        if len(rows) != 1:
            raise ValueError("missing process measurements")
        elapsed, calls, unknown, clients, errors, frames = map(int, rows[0])
        if unknown or errors or not clients or not calls or frames < (2 if stage == "stop" else 1):
            raise ValueError("native file or display protocol failure")
        result[stage] = dict(elapsed_ms=elapsed, calls=calls, frames=frames)
    return result


def registration_files(verifier, disk):
    """Re-mount for each read. Never export the generated id or any contents."""
    stats = {}
    ids = set()
    for subdir, kind in (("applications", "desktop"), ("dbus-1/services", "service")):
        path = "/home/user/orbdata/.local/share/" + subdir
        result = subprocess.run([verifier, "list", disk, path], timeout=7, capture_output=True)
        names = result.stdout.split(b"\0")
        if result.returncode or len(names) != 2 or names[1]:
            raise ValueError("expected exactly one saved registration file")
        name = names[0].decode("ascii")
        match = re.fullmatch(r"org\.telegram\.desktop\.([a-zA-Z0-9_-]+)\." + kind, name)
        if not match or not 56 < len(name) <= 255:
            raise ValueError("missing full-length application or service name")
        ids.add(match[1])
        saved = subprocess.run([verifier, "read", disk, path + "/" + name], timeout=7, capture_output=True)
        if saved.returncode or not saved.stdout:
            raise ValueError("unreadable application or service registration")
        stats[kind] = dict(name_bytes=len(name), file_bytes=len(saved.stdout))
    if len(ids) != 1:
        raise ValueError("desktop and service refer to different instances")
    return stats


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    timings = {}
    log = telegram.desktop(qmp, out, serial, HELPER, 1200, timings=timings,
                           native=True, settings=True, folder=True)
    _, command, capture, persisted = actions(qmp, out, root, verifier, "home")
    gui["wait_for_gui_cycles"](serial, 2)
    command("ls orbdata")
    capture("folder")
    command("ls " + DATA.rstrip("/"))
    capture("telegram")
    result = check(log)
    command("ls orbdata/.local/share/applications")
    capture("applications")
    command("ls orbdata/.local/share/dbus-1/services")
    capture("services")
    persisted("orbdata/seed", b"orbita")
    # Never export session data. Check presence and byte counts only.
    found = {}
    until = time.monotonic() + 45
    while time.monotonic() < until:
        for name in ("log.txt", "tdata/settingss", "tdata/settings0", "tdata/settings1"):
            if name in found:
                continue
            path = "/home/user/" + DATA + name
            r = subprocess.run([verifier, "read", root / "disk.img", path],
                               capture_output=True, timeout=7)
            if r.returncode == 0 and r.stdout:
                found[name] = len(r.stdout)
        if "log.txt" in found and any(n.startswith("tdata/") for n in found):
            break
        time.sleep(.4)
    if "log.txt" not in found or not any(n.startswith("tdata/") for n in found):
        raise ValueError("both Telegram log and preferences must reach the OrbitaFS folder")
    result.update(files=found, host_timings_ms=timings)
    if "vfs sync deferred " in serial.read_text(errors="replace"):
        raise ValueError("OrbitaFS reported deferred entries")
    result["registrations"] = registration_files(verifier, root / "disk.img")
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ORBITA_TELEGRAM_FOLDER_PASS", result, flush=True)


if __name__ == "__main__":
    opts = arguments(__doc__).parse_args()
    run(opts, exercise, seed=lambda disk: create(disk, 32), cpus=1, network=False,
        desktop_mode=(1920, 1080, 3072))
