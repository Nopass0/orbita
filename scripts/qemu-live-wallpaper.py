#!/usr/bin/env python3
"""Record and verify a real live-wallpaper selection in an Orbita QEMU guest."""

import argparse
import hashlib
import json
from pathlib import Path
import runpy
import subprocess
import time


def roi_pixels(frame):
    """Sample RGBs on bare desktop, right of Settings, away from clock/cursor."""
    w, h, rgb = frame
    return b"".join(rgb[i:i + 3]
                    for y in range(h * 12 // 100, h * 87 // 100, 4)
                    for x in range(w * 76 // 100, w * 98 // 100, 4)
                    for i in [(y * w + x) * 3])


def changes(a, b):
    """Count sampled pixels with a meaningful RGB difference."""
    return sum(sum(abs(a[i + j] - b[i + j]) for j in range(3)) >= 12
               for i in range(0, len(a), 3))


def encode(output, entries):
    """Preserve monotonic sample timing without interpolation or animation."""
    times = [e["t"] for e in entries]
    content = ["ffconcat version 1.0"]
    for i, e in enumerate(entries):
        duration = max(0.001, times[i + 1] - times[i]) if i + 1 < len(entries) else 0.1
        content += [f"file {e['path'].name}", "option framerate 1000", f"duration {duration:.6f}"]
    content += [f"file {entries[-1]['path'].name}", "option framerate 1000"]
    (output / "recording.ffconcat").write_text("\n".join(content) + "\n")
    subprocess.run([
        "ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-y",
        "-threads", "2", "-filter_threads", "2", "-f", "concat", "-safe", "0",
        "-i", "recording.ffconcat", "-c:v", "libx264", "-threads", "2",
        "-preset", "fast", "-crf", "20", "-pix_fmt", "yuv420p",
        "-fps_mode", "vfr", "-movflags", "+faststart", "live-wallpaper.mp4",
    ], cwd=output, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gui-smoke", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--wallpaper-index", type=int, choices=range(9, 13), default=9)
    parser.add_argument("--seconds", type=float, default=6)
    parser.add_argument("--rate", type=float, default=10)
    parser.add_argument("--probe-static", action="store_true",
                        help="Verify pointer path against the old nine-option build only")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    if not 3 <= args.seconds <= 30 or not 2 <= args.rate <= 20:
        parser.error("use 3–30 seconds and 2–20 captures per second")
    shared = runpy.run_path(str(args.gui_smoke.resolve()))
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    serial = output / "serial.log"
    if serial.exists():
        parser.error(f"use a new output directory; found {serial}")
    qemu = [a.replace("{serial}", str(serial)) for a in args.qemu]
    if qemu == args.qemu:
        parser.error("include -serial 'file:{serial}' in the QEMU command")
    with (output / "qemu.stderr").open("wb") as stderr:
        proc = subprocess.Popen([*qemu, "-qmp", "stdio"], stdin=subprocess.PIPE,
                                stdout=subprocess.PIPE, stderr=stderr)
        try:
            record(args, output, serial, shared, proc)
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def record(args, output, serial, shared, proc):
    qmp = shared["Qmp"](proc.stdout, proc.stdin)
    entries = []
    began = time.monotonic()
    last_digest = None

    def tick():
        if not entries or args.probe_static:
            shared["wait_for_gui_cycles"](serial, count=1, timeout=65)
            return
        # Keep recording while input is getting processed. Responses are
        # tied to serial timestamps, not guessed from a fixed QEMU speed.
        marker = "gui stats updates_per_s="
        start_count = serial.read_text(errors="replace").count(marker)
        deadline = time.monotonic() + 65
        while time.monotonic() < deadline:
            started = time.monotonic()
            shot("interaction")
            log = serial.read_text(errors="replace")
            if "PANIC:" in log or "Exception Type" in log:
                raise AssertionError("guest stopped during pointer interaction")
            if log.count(marker) > start_count:
                return
            time.sleep(max(0, started + 1 / args.rate - time.monotonic()))
        raise TimeoutError("guest did not process pointer interaction")

    def shot(label):
        nonlocal last_digest
        path = output / f"{len(entries):03d}-{label}.ppm"
        before = time.monotonic()
        qmp.call("screendump", filename=str(path))
        after = time.monotonic()
        frame = shared["read_ppm"](path)
        if frame[:2] != (1920, 1080):
            raise AssertionError(f"expected fresh 1920×1080 desktop, got {frame[:2]}")
        # QEMU TCG may display the very same frame for several seconds. Save
        # disk space on unchanged intermediate frames without shortening time.
        if label != "wallpaper-motion" and not args.probe_static:
            digest = hashlib.blake2b(frame[2], digest_size=12).digest()
            if label == "interaction" and digest == last_digest:
                path.unlink()
                return frame
            last_digest = digest
        entries.append({"label": label, "path": path, "t": (before + after) / 2 - began})
        return frame

    def move(x, y):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(v * 32767 / n)}}
            for axis, v, n in (("x", x, 1920), ("y", y, 1080))
        ])

    def click(x, y, button):
        move(x, y)
        tick()
        for down in (True, False):
            qmp.call("input-send-event", events=[
                {"type": "btn", "data": {"down": down, "button": button}},
            ])
            tick()

    shared["wait_ready"](serial, "software", timeout=110)
    tick()
    if "pointer = virtio-tablet" not in serial.read_text(errors="replace"):
        raise AssertionError("attach QEMU -device virtio-tablet-pci")
    baseline = roi_pixels(shot("initial-desktop"))
    # Desktop > «Обои и оформление»: y=180 + 6 pad + 3×36 + 9 separator + 18.
    click(260, 180, "right")
    shot("desktop-context-menu")
    click(305, 321, "left")
    settings = shot("settings-appearance")
    # Fresh 1920×1080 Settings window rect=(450,200,900,600); Appearance
    # area's base y=262, thumbnails 93.75 high. Dropdown center=(1196,590).
    click(1196, 590, "left")
    opened = shot("wallpaper-dropdown")
    if changes(roi_settings(settings), roi_settings(opened)) < 80:
        raise AssertionError("wallpaper dropdown did not open")
    index = 8 if args.probe_static else args.wallpaper_index
    popup_h = 12 + 36 * (9 if args.probe_static else 13)
    anchor_y = 614
    popup_y = anchor_y if anchor_y + popup_h <= 1072 else max(8, anchor_y - popup_h - 6)
    click(1196, popup_y + 24 + 36 * index, "left")
    selected = shot("wallpaper-selected")
    if changes(baseline, roi_pixels(selected)) < 80:
        raise AssertionError("dropdown row did not change the wallpaper")
    click(1322, 223, "left")
    move(145, 40)
    tick()

    # Compare only inactive wallpaper pixels after the Settings window closes.
    samples = []
    closed = shot("settings-closed")
    if changes(roi_settings(selected), roi_settings(closed)) < 80:
        raise AssertionError("Settings did not close")
    begin = time.monotonic()
    interval = 1.0 / args.rate
    for frame_index in range(round(args.seconds * args.rate)):
        time.sleep(max(0, begin + frame_index * interval - time.monotonic()))
        samples.append(roi_pixels(shot("wallpaper-motion")))
    distinct = []
    threshold = 8
    for sample in samples:
        if all(changes(sample, past) >= threshold for past in distinct):
            distinct.append(sample)
            if len(distinct) >= 3:
                break
    if len(distinct) < 3 and not args.probe_static:
        raise AssertionError("fewer than 3 distinguishable frames in the exposed wallpaper region")
    if len(distinct) != 1 and args.probe_static:
        raise AssertionError("static build unexpectedly produced motion")
    if any(marker in serial.read_text(errors="replace") for marker in ("PANIC:", "Exception Type")):
        raise AssertionError("guest stopped during wallpaper playback")
    report = {
        "wallpaper_index": index,
        "backend": "software",
        "resolution": [1920, 1080],
        "motion_capture_samples": len(samples),
        "meaningfully_distinct_wallpaper_frames_lower_bound": len(distinct),
        "minimum_changed_pixels_between_distinct_frames": threshold,
        "wallpaper_roi_percent": [76, 12, 98, 87],
        "max_adjacent_sample_pixel_delta": max(changes(a, b) for a, b in zip(samples, samples[1:])),
        "capture_seconds": round(entries[-1]["t"] - entries[-len(samples)]["t"], 3),
        "screenshots": [{"label": e["label"], "name": e["path"].name,
                         "monotonic_offset_s": round(e["t"] - entries[0]["t"], 6)}
                        for e in entries],
    }
    (output / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    if not args.probe_static:
        encode(output, entries)
    print(f"wallpaper index {index}: {len(distinct)} distinct frames, {len(samples)} samples")


def roi_settings(frame):
    w, _, rgb = frame
    return b"".join(rgb[i:i + 3]
                    for y in range(135, 975, 5)
                    for x in range(1110, 1310, 5)
                    for i in [(y * w + x) * 3])


if __name__ == "__main__":
    main()
