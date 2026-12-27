#!/usr/bin/env python3
"""Verify Ctrl+C, Ctrl+V and Ctrl+X across isolated processes on a real guest."""
from pathlib import Path
import re
import runpy
import time

from gui_fixture import actions, arguments, gui, run, touch

office_view = runpy.run_path(str(Path(__file__).with_name("qemu-office.py")))["office_view"]


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "clip")

    def launch(name):
        key("meta_l")
        gui["wait_for_gui_cycles"](serial, 1)
        for letter in "office":
            key(letter)
        gui["wait_for_gui_cycles"](serial, 1)
        key("ret")
        until = time.monotonic() + 85
        while True:
            frame = capture(name)
            try:
                view = office_view(frame)
            except RuntimeError:
                view = None
            if view and len(owners()) == (1 if name == "source" else 2):
                return view
            if time.monotonic() > until:
                raise RuntimeError(f"window {name} not mounted")

    def owners():
        return set(re.findall(r"native window opened office pid=(\d+)",
                              serial.read_text(errors="replace")))

    def verify(file, expected):
        key("ctrl", "shift", "s")
        gui["wait_for_gui_cycles"](serial, 2)
        data = persisted(file, expected)
        (out / file).write_bytes(data)

    gui["wait_ready"](serial, "software", 140)
    gui["wait_for_gui_cycles"](serial, 1)
    xy = launch("source")
    for letter in "north\t18\nsouth\t24":
        key({"\t": "tab", "\n": "ret"}.get(letter, letter))
    key("ctrl", "a")
    capture("selected")
    key("ctrl", "c")
    gui["wait_for_gui_cycles"](serial, 2)
    key("alt", "f4")
    gui["wait_for_gui_cycles"](serial, 2)
    xy = launch("destination")
    touch(qmp, *xy(333, 32))
    gui["wait_for_gui_cycles"](serial, 1)
    key("ctrl", "v")
    capture("table")
    verify("Sheet-001.csv", b"north,18\r\nsouth,24\r\n")
    key("ctrl", "x")
    gui["wait_for_gui_cycles"](serial, 2)
    verify("Sheet-002.csv", b",18\r\nsouth,24\r\n")
    key("alt", "f4")
    gui["wait_for_gui_cycles"](serial, 2)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 1)
    for letter in "bg office":
        key(letter if letter != " " else "spc")
    key("ret")
    until = time.monotonic() + 85
    while True:
        try:
            office_view(capture("third"))
            break
        except RuntimeError:
            if time.monotonic() > until:
                raise
    key("ctrl", "v")
    capture("pasted")
    verify("Document-001.txt", b"north")
    key("alt", "f4")
    until = time.monotonic() + 45
    while time.monotonic() < until:
        exits = re.findall(r"desktop job office exit=(\d+)", serial.read_text(errors="replace"))
        if exits == ["0", "0", "0"] and len(owners()) == 3:
            print("OFFICE_CLIPBOARD_PASS three independent processes", flush=True)
            return
        time.sleep(0.25)
    raise RuntimeError(f"expected three Office processes with clean exits, got {owners()} {exits}")


if __name__ == "__main__":
    run(arguments(__doc__).parse_args(), exercise, memory_mib=1024, cpus=3)
