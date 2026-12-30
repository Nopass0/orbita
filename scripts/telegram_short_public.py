"""Export only checked controls and closed-schema reports from the offline CI trial."""
import json
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import sys

import elf_telegram as tg
import frame_timing as timing
import telegram_short_input as short
import telegram_short_record as video
import telegram_short_response as response
import telegram_short_work as work
import telegram_short_view as view
from gui_fixture import gui


API = runpy.run_path(str(Path(__file__).with_name("qemu-telegram-short.py")))
SETTINGS = short.config(65, 25, 80)
STAGES = {*short.EVENTS, *short.GESTURES, "window", "receipts"}


def exists(path):
    if path.is_symlink():
        raise ValueError("refusing a linked artifact")
    return path.exists()


def read(path):
    if not exists(path) or not path.is_file() or path.stat().st_size > 256 * 1024:
        raise ValueError("missing or oversized measurement")
    return json.loads(path.read_text())


def public(row, *, done, measured=False):
    """Never forward journal text, unexpected keys or a guest error message."""
    stage = row["stage"]
    values = row["host_observed_ns"]
    if (stage not in STAGES or short.config(**row["settings"]) != SETTINGS
            or not set(values) <= {*short.EVENTS, "run_release_to_window_log",
                                   *(name + "_hold" for name in short.GESTURES)}
            or any(type(n) is not int or not 0 < n < 1 << 63 for n in values.values())):
        raise ValueError("invalid short trial")
    result = dict(stage=stage, settings=SETTINGS, host_observed_ns=values)
    events = timing.checked(row, set(values) & set(short.EVENTS))
    if events is None:
        raise ValueError("missing capture intervals")
    timing.add(result, events)
    if done:
        short.check(row)
        API["summary"]([row], SETTINGS, measured, input_profile=response.KEY in row)
        if measured:
            result["guest_start"] = row["guest_start"]
        if response.KEY in row:
            result[response.KEY] = row[response.KEY]
        if work.KEY in row:
            result[work.KEY] = work.check(row[work.KEY])
        if (not re.fullmatch(r"[0-9a-f]{64}", row["efi_sha256"])
                or type(row["pid"]) is not int or not 0 < row["pid"] < 2**32):
            raise ValueError("invalid session")
        result.update(efi_sha256=row["efi_sha256"], sha256=row["sha256"], pid=row["pid"],
                      screenshots=row["screenshots"], network=False, device_writes=0,
                      run_clicks=1, welcome_clicks=1, settings_clicks=1)
    return result


def images(source, dest, events, sample=None, *, keep=None):
    """Require the actual controls again before publishing a screenshot."""
    def read_frame(name):
        path = source / f"short-{name}.ppm"
        if not exists(path) or not path.is_file() or path.stat().st_size > 7 << 20:
            raise ValueError("missing source screenshot")
        return gui["read_ppm"](path)

    if sample is not None:
        response.verify_images(sample, read_frame)

    def frame(name, accept):
        if name not in events:
            return None, None
        path = source / f"short-{name}.ppm"
        shot = read_frame(name)
        match = accept(shot)
        if not match:
            raise ValueError("unverified screenshot")
        if keep is not None and not keep(name, shot):
            return shot, match
        subprocess.run(["ffmpeg", "-nostdin", "-xerror", "-v", "error", "-threads", "1",
                        "-i", str(path), "-map_metadata", "-1", "-frames:v", "1", "-threads", "1",
                        "-n", str(dest / f"{name}.png")], check=True, timeout=30)
        return shot, match

    def pair(key, accept):
        _, match = frame(key, accept)
        return frame(key + "_confirmed", lambda f: match and accept(f) == match and match)

    _, box = pair(short.PAIRS[0], lambda f: view.surface(f, tg.welcome_button(f)))
    if box:
        frame("start_release_to_navigation", lambda f: view.navigation(f, box))
        form, anchor = pair(short.PAIRS[1], lambda f: view.form(f, box))
        if form:
            frame("move_to_settings_cursor", lambda f: view.cursor(form, f, box, anchor))
            pair(short.PAIRS[2], lambda f: view.panel(f, box))


def publish(root, target):
    if not exists(root) or not root.is_dir():
        raise ValueError("missing short proof")
    target.mkdir()
    rows = []
    for i in range(1, 4):
        source, dest = root / f"run-{i}", target / f"run-{i}"
        if not exists(source):
            break
        done = exists(source / "short.json")
        name = "short.json" if done else "short-failure.json"
        if not exists(source / name):
            break
        row = read(source / name)
        safe = public(row, done=done)
        dest.mkdir()
        images(source, dest, safe[timing.KEY]["events"], safe.get(response.KEY))
        API["write"](dest, name, safe)
        if not done:
            break
        rows.append(row)
    if len(rows) != 3:
        API["write"](target, "failed.json", dict(completed=len(rows), requested=3))
        if exists(root / "summary.json"):
            raise ValueError("summary for incomplete short series")
        return
    summary = API["summary"](rows, SETTINGS, False, input_profile=response.KEY in rows[0])
    if read(root / "summary.json") != summary:
        raise ValueError("unmatched timing aggregate")
    API["write"](target, "summary.json", summary)
    source, dest = root / "video", target / "video"
    if exists(source) and exists(source / "telegram.mp4"):
        if response.KEY in summary:
            raise ValueError("input profile excludes a video boot")
        replay = read(source / "short.json")
        API["summary"]([replay], dict(SETTINGS, stable_ms=250), False)
        if any(replay[k] != rows[0][k] for k in ("efi_sha256", "sha256", "system_files", "common_fat")):
            raise ValueError("recorded another image")
        metadata = video.check(read(source / "recording.json"))
        video.verify(source, filename="telegram.mp4")
        dest.mkdir()
        API["write"](dest, "recording.json", metadata)
        shutil.copyfile(source / "telegram.mp4", dest / "telegram.mp4")


if __name__ == "__main__":
    publish(Path(sys.argv[1]), Path(sys.argv[2]))
