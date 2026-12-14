#!/usr/bin/env python3
"""Prove Files design updates in one guest without reopening the window."""
import argparse
import json
import runpy
import subprocess
import time
from pathlib import Path

shared = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--output", type=Path, required=True)
parser.add_argument("--disk", type=Path, required=True)
parser.add_argument("--verifier", type=Path, required=True)
mode = parser.add_mutually_exclusive_group()
mode.add_argument("--sidebar-hidden", action="store_true", help="verify a collapsed sidebar and surviving keyboard navigation")
mode.add_argument("--sidebar-width", action="store_true", help="verify geometry and expanded mouse target")
mode.add_argument("--css-comments", action="store_true", help="verify valid CSS comments and last-good CSS after refusal")
parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
args = parser.parse_args()
args.output.mkdir(parents=True, exist_ok=True)
serial = args.output / "serial.log"
proc = subprocess.Popen([*args.qemu, "-qmp", "stdio"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
try:
    qmp = shared["Qmp"](proc.stdout, proc.stdin)

    def tick():
        shared["wait_for_gui_cycles"](serial, count=1, timeout=70)

    def send(*names, hold=165):
        qmp.call("send-key", keys=[{"type": "qcode", "data": name} for name in names],
                 **{"hold-time": hold})

    def key(*names):
        send(*names)
        tick()

    def move(x, y):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(value * 32767 / dimension)}}
            for axis, value, dimension in (("x", x, width), ("y", y, height))
        ])
        tick()

    def click(x, y):
        move(x, y)
        for down in [True, False]:
            qmp.call("input-send-event", events=[
                {"type": "btn", "data": {"down": down, "button": "left"}},
            ])
            tick()

    def shot(name):
        path = (args.output / f"{name}.ppm").resolve()
        qmp.call("screendump", filename=str(path))
        return shared["read_ppm"](path)

    def text(chars):
        shared["type_console_text"](chars, send, after_key=lambda: time.sleep(0.30))
        tick()

    def verify(mode):
        subprocess.run([str(args.verifier), mode, str(args.disk)], check=True)

    shared["wait_ready"](serial, "software", 110)
    tick()
    width, height = shot("desktop")[:2]
    assert (width, height) == (1920, 1080), "test coordinates require 1920×1080"
    assert "pointer = virtio-tablet" in serial.read_text(errors="replace")
    key("ctrl", "shift", "n")  # The only Files window opened for the entire run.
    # 860×540 Files on a 1920×1080 desktop; side row offset from body.
    x, y = 518, 646
    move(400, 430)
    baseline = shot("files-up-stock")

    def submit(line, label=None):
        text(line)
        if label is not None:
            shot(f"files-up-command-{label}")
        key("ret")

    def apply_template(number, target="layout.html"):
        # Copy the seeded *source only* through the real clipboard. The
        # destination is written solely by the real editor Ctrl+S.
        key("ctrl", "alt", "t")
        submit(f"edit z{number}", f"source-{number}")
        shot(f"files-up-template-{number}")
        key("ctrl", "a")
        key("ctrl", "c")
        key("ctrl", "w")
        submit(f"edit /system/ui/apps/files/{target}", f"target-{number}")
        shot(f"files-up-opened-{number}")
        key("ctrl", "a")
        key("ctrl", "v")
        shot(f"files-up-pasted-{number}")
        key("ctrl", "s")
        shot(f"files-up-saved-{number}")
        if number in (2, 7):
            before = shared["read_ppm"](args.output / f"files-up-pasted-{number}.ppm")
            after = shared["read_ppm"](args.output / f"files-up-saved-{number}.ppm")
            assert changed(crop(before, 1610, 136, 1850, 187), crop(after, 1610, 136, 1850, 187)) > 500, "invalid save produced no warning toast"
        key("ctrl", "w")
        key("ctrl", "w")
        move(400, 430)

    def record_path(number, mode):
        # Ctrl+Alt+T inherits cwd from the same focused Files window.
        key("ctrl", "alt", "t")
        before = shared["disk_sync_count"](serial)
        submit(f"pwd > up{number}")
        shared["wait_for_disk_sync"](serial, before, timeout=80)
        verify(mode)
        key("ctrl", "w")
        move(400, 430)

    def crop(image, left, top, right, bottom):
        _, _, data = image
        return b"".join(data[(row*width+left)*3:(row*width+right)*3]
                        for row in range(top, bottom))

    def changed(a, b):
        return sum(p != q for p, q in zip(a, b))

    def row(image):
        return crop(image, 495, 636, 655, 656)

    def title(image):
        return crop(image, 500, 237, 600, 264)

    if args.css_comments:
        def count_color(image, rgb):
            data = crop(image, 780, 397, 1320, 700)
            return sum(data[i:i+3] == rgb for i in range(0, len(data), 3))
        good = bytes.fromhex("214563")
        rejected_color = bytes.fromhex("862443")
        assert count_color(baseline, good) == 0
        apply_template(6, "dark.css")
        accepted = shot("files-css-comments-accepted")
        count = count_color(accepted, good)
        assert count >= 1000, "the exact new material was not drawn"
        assert changed(title(baseline), title(accepted)) == 0, "the same window lost its title style"
        record_path(8, "css-valid")
        apply_template(7, "dark.css")
        denied = shot("files-css-comments-rejected")
        assert count_color(denied, good) >= 1000, "invalid CSS replaced the last good material"
        assert count_color(denied, rejected_color) == 0, "the rejected color was used"
        assert changed(title(accepted), title(denied)) == 0
        record_path(9, "css-invalid")
        (args.output / "files-css-comments.json").write_text(json.dumps({
            "same_window": True, "accepted_color": "#214563", "accepted_color_pixels": count,
            "invalid_kept_exact_snapshot": True, "resolution": [width, height],
        }, indent=2) + "\n")
    elif args.sidebar_hidden:
        apply_template(5)
        collapsed = shot("files-sidebar-collapsed")
        assert changed(crop(baseline, 490, 622, 650, 657),
                       crop(collapsed, 490, 622, 650, 657)) > 500, "navigation did not repaint"
        assert changed(title(baseline), title(collapsed)) == 0, "Files title moved or lost focus"
        click(x, y)
        record_path(6, "collapsed-click")
        key("backspace")
        record_path(7, "collapsed-backspace")
        (args.output / "files-sidebar-hidden.json").write_text(json.dumps({
            "same_window": True, "navigation_width": 0, "layout_comments_kept": True, "old_target_cwd": "/home/user",
            "backspace_cwd": "/home", "pointer": [x, y], "resolution": [width, height],
        }, indent=2) + "\n")
    elif args.sidebar_width:
        # Beyond the old sidebar (x ends at 682) but inside the new button.
        x = 716
        click(x, y)
        record_path(4, "width-before")
        apply_template(4)
        wider = shot("files-width-270")
        assert changed(crop(baseline, 690, 329, 724, 444), crop(wider, 690, 329, 724, 444)) > 500, "new sidebar area did not repaint"
        assert changed(title(baseline), title(wider)) == 0, "Files title moved or lost focus"
        click(x, y)
        move(400, 430)
        shot("files-width-parent")
        record_path(5, "width-after")
        (args.output / "files-design-width.json").write_text(json.dumps({
            "same_window": True, "default_width": 212, "edited_width": 270,
            "old_target_cwd": "/home/user", "new_target_cwd": "/home",
            "pointer": [x, y], "resolution": [width, height],
        }, indent=2) + "\n")
    else:
        apply_template(1)
        hidden = shot("files-up-hidden")
        assert changed(row(baseline), row(hidden)) > 100, "parent control did not disappear"
        click(x, y)
        record_path(1, "hidden")

        apply_template(2)
        rejected = shot("files-up-rejected")
        assert changed(row(hidden), row(rejected)) == 0, "invalid layout changed the hidden control"
        click(x, y)
        record_path(2, "rejected")

        apply_template(3)
        restored = shot("files-up-restored")
        assert changed(row(hidden), row(restored)) > 100, "parent control did not return"
        for frame in (hidden, rejected, restored):
            assert changed(title(baseline), title(frame)) == 0, "Files title moved or lost focus"
        click(x, y)
        move(400, 430)
        shot("files-up-parent")
        record_path(3, "restored")
        (args.output / "files-design-result.json").write_text(json.dumps({
            "same_window": True, "invalid_kept_snapshot_and_button_hidden": True,
            "restored_clicked_at_same_position": True, "subsequent_cwd": "/home",
            "pointer": [x, y], "resolution": [width, height],
        }, indent=2) + "\n")
finally:
    proc.terminate()
    try:
        proc.wait(timeout=12)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()
