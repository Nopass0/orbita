"""Offline picker protocol shared by Activity and Fragment document recipients."""
import hashlib
import json
from pathlib import Path
import runpy
from typing import Callable, NamedTuple

import apk_phone_trace as trace

content = runpy.run_path(str(Path(__file__).with_name("qemu-apk-content.py")))
FILE = "/home/user/Документы/Note.txt"
DATA = "Orbita — привет".encode()


class Document(NamedTuple):
    source: str
    saved: str
    state: str
    sha256: str
    steps: tuple
    visible: Callable
    initial: str
    marker: str
    select_y: int
    menu: bool = False

    def unchanged(self, read, expected, installed):
        trace.require(read(self.source) == expected, "different source APK")
        trace.require(read(self.saved) == (expected if installed else None), "unexpected APK installation")
        trace.require(read(FILE) == DATA, "document changed")
        trace.require(read(self.state) is None, "unexpected private profile")

    def exercise(self, phone, read, wait, expected, *, arm):
        def serial():
            return phone.log.read_text(errors="replace")

        trace.require(hashlib.sha256(expected).hexdigest() == self.sha256, "wrong signed APK")
        self.unchanged(read, expected, False)
        before = trace.android["review"](phone, False)
        self.unchanged(read, expected, False)
        trace.audit(serial(), arm, ())
        trace.tap(phone, 340, 944, 2)
        wait()
        installed = phone.frame("installed", lambda f: trace.fraction(f, before, trace.SHEET, 35) > 0.022)
        self.unchanged(read, expected, True)
        trace.audit(serial(), arm, ())
        masks, history, sequence = {}, [], ()

        def stage(name, ready):
            nonlocal sequence
            label, group = self.steps[len(history)]
            trace.require(label == name, "wrong document step")
            sequence += group
            frame = phone.frame(name, lambda f: len(trace.events(serial(), arm)) >= len(sequence) and ready(f))
            self.unchanged(read, expected, True)
            trace.audit(serial(), arm, sequence)
            history.append({"frame": name, "events": group})
            return frame

        def screen(name, status, kind="main"):
            frame = stage(name, lambda f: trace.fraction(f, installed, trace.SHEET) > 0.07
                          and self.visible(f, kind, status, masks) is not None)
            found = self.visible(frame, kind, status, masks)
            for label, mask in found.items():
                masks.setdefault(label, mask)
            history[-1]["status_pixels"] = len(found[status])

        trace.tap(phone, 340, 944, 3)
        screen("opened", self.initial)
        for name, allow in (("cancelled", False), ("document", True)):
            if self.menu:
                trace.tap(phone, 405, 144, 3)
                screen(name + "-menu", "Read text", "menu")
            trace.tap(phone, 405, self.select_y, 3)
            picker = stage(name + "-picker", lambda f: not content["choices"](f)
                           and trace.android["contrast"](f, content["item"], 45) > 130)
            trace.tap(phone, 196, 277, 3)
            dialog = stage(name + "-confirm", lambda f: content["primary"](f, content["confirmation"])
                           and trace.fraction(f, picker, (60, 385, 420, 600), 28) > 0.02)
            rows = content["bands"](dialog, 399, 572, 712,
                                    lambda r, g, b: b > 170 and b > g + 40 and b > r + 65)
            trace.require(len(rows) == 1, "missing distinct confirmation control")
            # No result or file change before the user's explicit choice.
            trace.tap(phone, 352 if allow else 126, rows[0], 3)
            screen(name, DATA.decode() if allow else "Cancelled")

        if self.menu:
            trace.tap(phone, 405, 215, 3)
            screen("cleared", self.initial)
        trace.require(len(history) == len(self.steps), "incomplete document trace")
        self.unchanged(read, expected, True)
        records = trace.audit(serial(), arm, sequence)
        result = {"target": "arm64" if arm else "x86_64", "apk_sha256": self.sha256,
                  "input_bytes": len(DATA), "input_sha256": hashlib.sha256(DATA).hexdigest(),
                  "code_bytes": records[0][0], "events": [r[1:] for r in records], "steps": history}
        (phone.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
        print(self.marker, result, flush=True)
