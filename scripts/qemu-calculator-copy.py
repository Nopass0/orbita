#!/usr/bin/env python3
"""Exercise the Calculator Copy slot through guest input and disk evidence."""

import argparse
import json
from pathlib import Path
import runpy
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--disk", type=Path, required=True)
    parser.add_argument("--verifier", type=Path, required=True)
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    shared = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
    assert args.output.is_dir()
    serial = args.output / "serial.log"
    proc = subprocess.Popen(
        [*args.qemu, "-qmp", "stdio"], stdin=subprocess.PIPE, stdout=subprocess.PIPE
    )
    try:
        qmp = shared["Qmp"](proc.stdout, proc.stdin)

        def tick():
            shared["wait_for_gui_cycles"](serial, count=1, timeout=60)

        def send(*names, hold=160):
            qmp.call("send-key", keys=[{"type": "qcode", "data": n} for n in names],
                     **{"hold-time": hold})

        def key(*names):
            send(*names)
            tick()

        def text(value):
            shared["type_console_text"](value, send, after_key=lambda: time.sleep(0.35))
            tick()

        def submit(value):
            text(value)
            key("ret")

        def shot(name):
            path = (args.output / f"{name}.ppm").resolve()
            qmp.call("screendump", filename=str(path))
            return shared["read_ppm"](path)

        def move(x, y):
            qmp.call("input-send-event", events=[
                {"type": "abs", "data": {"axis": axis,
                 "value": round(value * 32767 / dimension)}}
                for axis, value, dimension in (("x", x, width), ("y", y, height))
            ])
            tick()

        def click(x, y):
            move(x, y)
            for down in (True, False):
                qmp.call("input-send-event", events=[{"type": "btn", "data": {
                    "down": down, "button": "left"}}])
                tick()
            move(570, 295)

        def apply_layout(seed):
            # Focus the same terminal; edit and save the live layout via the
            # real editor and shared clipboard, never through a host-side write.
            key("alt", "tab")
            submit(f"edit /home/user/{seed}")
            key("ctrl", "a")
            key("ctrl", "c")
            key("ctrl", "w")
            submit("edit /system/ui/apps/calculator/layout.html")
            key("ctrl", "a")
            key("ctrl", "v")
            before = shared["disk_sync_count"](serial)
            key("ctrl", "s")
            shared["wait_for_disk_sync"](serial, before, timeout=60)
            key("ctrl", "w")
            if seed == "ch":
                submit("edit /home/user/clip")
                key("ctrl", "a")
                key("ctrl", "c")
                key("ctrl", "w")
            key("alt", "tab")

        def save_clip(name):
            key("alt", "tab")
            text(f"write /home/user/{name} ")
            key("ctrl", "v")
            before = shared["disk_sync_count"](serial)
            key("ret")
            shared["wait_for_disk_sync"](serial, before, timeout=60)
            key("alt", "tab")

        def verify(mode):
            subprocess.run([str(args.verifier.resolve()), mode, str(args.disk.resolve())],
                           check=True)

        def crop(image, cx, cy, w, h):
            assert image[:2] == (width, height)
            data = image[2]
            return b"".join(data[(y * width + cx) * 3:(y * width + cx + w) * 3]
                            for y in range(cy, cy + h))

        shared["wait_ready"](serial, "software", 105)
        tick()
        width, height = shot("desktop")[:2]
        assert (width, height) == (1920, 1080), "fixture coordinates require 1920×1080"
        assert "pointer = virtio-tablet" in serial.read_text(errors="replace")
        key("ctrl", "alt", "t")
        submit("open calculator")
        text("1/4")
        key("ret")
        move(570, 295)
        stock = shot("stock")
        print("CALC_STOCK_CAPTURED", flush=True)
        # At 1920×1080 this is window #2 (after Terminal): (742,328,380,400),
        # 46-pixel bar, body inset by 12, Copy at keypad row 4, column 1.
        x, y = 887, 692
        apply_layout("ch")
        hidden = shot("hidden")
        print("CALC_HIDDEN_CAPTURED", flush=True)
        a, b = [crop(frame, x - 29, y - 11, 58, 22) for frame in (stock, hidden)]
        assert sum(p != q for p, q in zip(a, b)) >= 150, "Copy slot did not repaint"
        click(x, y)
        save_clip("click-hidden")
        key("ctrl", "c")
        save_clip("key-hidden")
        verify("verify-hidden")

        apply_layout("cs")
        shown = shot("shown")
        print("CALC_SHOWN_CAPTURED", flush=True)
        assert crop(shown, x - 29, y - 11, 58, 22) == a, "Copy slot did not return"
        assert crop(shown, 768, 428, 210, 29) == crop(hidden, 768, 428, 210, 29), (
            "result changed during the same-window layout updates")
        click(x, y)
        save_clip("click-shown")
        verify("verify-shown")
        (args.output / "copy-result.json").write_text(json.dumps({
            "resolution": [width, height], "slot": [x, y],
            "hidden_click": "hold-copy", "hidden_keyboard": "0.25",
            "restored_click": "0.25", "same_window": True,
        }, indent=2) + "\n")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


if __name__ == "__main__":
    main()
