#!/usr/bin/env python3
"""Real pointer and keyboard Explorer smoke for a disposable 1920×1080 guest."""
import argparse
import json
import runpy
import subprocess
from pathlib import Path

shared = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--output", type=Path, required=True)
parser.add_argument("--disk", type=Path, required=True)
parser.add_argument("--verifier", type=Path, required=True)
parser.add_argument("--tags-only", action="store_true", help="test persistence and filtering from a fresh guest")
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

    def click(x, y, button="left"):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(value * 32767 / dimension)}}
            for axis, value, dimension in (("x", x, width), ("y", y, height))
        ])
        tick()
        for down in [True, False]:
            qmp.call("input-send-event", events=[
                {"type": "btn", "data": {"down": down, "button": button}},
            ])
            tick()

    def shot(name):
        path = (args.output / f"{name}.ppm").resolve()
        qmp.call("screendump", filename=str(path))
        return shared["read_ppm"](path)

    def text(chars):
        shared["type_console_text"](chars, send)
        tick()

    def verify(mode):
        subprocess.run([str(args.verifier), mode, str(args.disk)], check=True)

    shared["wait_ready"](serial, "software", 110)
    tick()
    width, height = shot("desktop")[:2]
    assert (width, height) == (1920, 1080), "test coordinates require 1920×1080"
    assert "pointer = virtio-tablet" in serial.read_text(errors="replace")
    if args.tags_only:
        key("ctrl", "shift", "n")
        key("down")
        key("ret")
        key("down")
        key("ret")
        click(1069, 249)
        click(750, 376, "right")
        shot("context-for-tag")
        synced = shared["disk_sync_count"](serial)
        click(808, 509)
        shot("after-tag-click")
        shared["wait_for_disk_sync"](serial, synced, timeout=70)
        verify("verify-explorer-tag")
        click(539, 572)
        shot("work-tag-filter")
        (args.output / "explorer-tag-result.json").write_text(
            json.dumps({"work_tag_persisted": True, "filter_screenshot": "work-tag-filter.ppm"}) + "\n")
    else:
        key("ctrl", "shift", "n")
        click(946, 250)
        shot("literal-address")
        key("ctrl", "c")
        key("esc")
        key("down")
        key("ret")
        key("down")
        key("ret")
        shot("nested")

        key("ctrl", "alt", "t")
        text("echo ")
        key("ctrl", "v")
        text(" > path.txt")
        synced = shared["disk_sync_count"](serial)
        key("ret")
        shared["wait_for_disk_sync"](serial, synced, timeout=70)
        key("ctrl", "w")

        click(1069, 249)
        shot("list")
        click(750, 333)
        shot("list-selection")
        click(750, 333, "right")
        shot("document-menu")
        click(810, 356)
        key("z")
        key("x")
        synced = shared["disk_sync_count"](serial)
        key("ctrl", "s")
        shared["wait_for_disk_sync"](serial, synced, timeout=70)
        shot("foreground-editor")
        verify("verify-editor")
        key("ctrl", "w")

        # The Explorer listing is not refreshed by the terminal's new file.
        click(750, 376, "right")
        shot("script-menu")
        synced = shared["disk_sync_count"](serial)
        click(810, 432)
        shared["wait_for_disk_sync"](serial, synced, timeout=70)
        shot("foreground-script-terminal")
        verify("verify-explorer-pointer")
        (args.output / "explorer-pointer-result.json").write_text(json.dumps({
            "literal_address_clipboard": True, "list_selected_file": True,
            "foreground_editor_saved": True, "explicit_context_script": True,
            "resolution": [width, height],
        }, indent=2) + "\n")
finally:
    proc.terminate()
    try:
        proc.wait(timeout=12)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()
