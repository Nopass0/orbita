#!/usr/bin/env python3
"""Fetch pinned release APKs separately, or run offline and export just PNGs and numbers."""
import argparse
import contextlib
import io
import json
from pathlib import Path
import runpy
import subprocess
import tempfile

import apk_phone_trace as trace
import phone_apk_ci as ci
from upstream_apps import download

HERE = Path(__file__).resolve().parent
RUN = "qemu-apk-receivers.py"
probe = runpy.run_path(str(HERE / RUN))
CASES = probe["CASES"]
SHARED = ("review", "installed", "restart-review", "written", "selection", "picker", "typed")
FRAMES = {
    "sview": (*SHARED, "main", "sent", "image", "image-returned", "movie", "movie-returned"),
    "copytext": (*SHARED, "reply", "exported", "empty", "pasted", "document-saved"),
    "linkcopier": (*SHARED, "reply", "exported", "empty", "pasted", "document-saved"),
}


def fetch(folder):
    folder.mkdir(parents=True)
    for name, spec in [("apksig.jar", probe["release"]["APKSIG"]),
                       *((name + ".apk", spec[0]) for name, spec in CASES.items())]:
        url, size, digest = spec
        hosts = ("dl.google.com",) if name.endswith(".jar") else ("github.com", "githubusercontent.com")
        record = download(url, hosts, folder / name, size)
        if record["bytes"] != size or record["sha256"] != digest:
            raise ValueError("unexpected release bytes")


def logs(raw, arch, name, success):
    arm = arch == "arm64"
    names = [name + "-install", name + "-reopen"] if arm else ["serial", "reboot"]
    expected = probe["EVENTS"][name]
    checked = []
    for label, sequence in zip(names, ((), expected)):
        path = raw / (label + ".log")
        if not path.exists() and not success:
            continue
        if path.is_symlink() or not path.is_file() or path.stat().st_size > 16 << 20:
            raise ValueError("invalid guest log")
        text = path.read_text(errors="replace")
        if success:
            with contextlib.redirect_stdout(io.StringIO()):
                rows = probe["audit"](text, arm, sequence)
        else:
            # Keep only bounded numeric diagnostics on failure. Never export
            # the raw serial output or treat partial observations as a pass.
            rows = trace.events(text, arm)[:8]
            if any(not (0 < code <= 4 << 20 and 0 < calls <= steps <= 4096)
                   for code, calls, steps in rows):
                raise ValueError("invalid event")
        checked.append(rows)
    return checked


def run(arch, fixtures, out):
    out.mkdir(parents=True)
    remaining, passed = ci.PNG_BUDGET, 0
    for name, frames in FRAMES.items():
        dest = out / name
        dest.mkdir()
        report = dict(ok=0, phase=1, exit=-1, frames=0)
        try:
            args = [RUN, "--receiver", name, "--apk", fixtures / (name + ".apk"),
                    "--apksig", fixtures / "apksig.jar"]
            with tempfile.TemporaryDirectory(prefix="orbita-receivers-") as tmp:
                raw = Path(tmp) / "raw"
                report["exit"] = ci.invoke(ci.command(arch, args, raw))
                success = report["exit"] == 0
                report["phase"] = 2
                report["boots"] = logs(raw, arch, name, success)
                if not success:
                    frames = tuple(f for f in (*frames, "failure", "timeout", "sample")
                                   if (raw / (f + ".ppm")).is_file())
                report["phase"] = 3
                for frame in frames:
                    data = ci.png(raw / (frame + ".ppm"), remaining)
                    (dest / (frame + ".png")).write_bytes(data)
                    report["frames"] += 1
                    remaining -= len(data)
                if success:
                    report.update(ok=1, phase=0)
                    passed += 1
        except (OSError, RuntimeError, ValueError, subprocess.SubprocessError):
            pass
        safe = json.dumps(report, sort_keys=True)
        (dest / "report.json").write_text(safe + "\n", encoding="ascii")
        print(arch, name, safe, flush=True)
    return int(passed != len(FRAMES))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("fetch", *ci.TARGETS))
    parser.add_argument("fixtures", type=Path)
    options = parser.parse_args()
    if options.action == "fetch":
        fetch(options.fixtures)
    else:
        raise SystemExit(run(options.action, options.fixtures,
                             Path("target/phone-receivers-" + options.action)))
