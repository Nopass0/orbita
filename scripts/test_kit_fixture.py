"""Offline test-kit desktop shared by the QMP lab scenarios."""
from pathlib import Path
import time

from gui_fixture import gui

MODE = (1280, 800, 1024)


class Kit:
    def __init__(self, qmp, out, root):
        self.qmp = qmp
        self.out = Path(out)
        self.serial = Path(root) / "serial.log"

    def wait(self, marker, offset=0, timeout=140):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self.serial.exists():
                log = self.serial.read_text(errors="replace")
                if "PANIC:" in log or "Exception Type" in log:
                    raise RuntimeError("test guest stopped")
                if marker in log[offset:]:
                    return log
            time.sleep(.2)
        raise TimeoutError(f"guest did not reach {marker!r}")

    def cycles(self, count=2):
        gui["wait_for_gui_cycles"](self.serial, count)

    def capture(self, name):
        self.cycles()
        path = self.out / f"{name}.ppm"
        self.qmp.call("screendump", filename=str(path.resolve()))
        shot = gui["read_ppm"](path)
        if shot[:2] != MODE[:2]:
            raise AssertionError(f"unexpected desktop mode {shot[:2]}")
        print("captured", path.name, flush=True)
        return shot

    def key(self, *codes, hold=65):
        self.qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                      **{"hold-time": hold})
        time.sleep(.1 + hold / 1000)

    def text(self, value):
        special = {
            " ": ("spc",), "-": ("minus",), "_": ("shift", "minus"),
            ".": ("dot",), ",": ("comma",), "/": ("slash",),
            '"': ("shift", "apostrophe"), "&": ("shift", "7"),
            ":": ("shift", "semicolon"), "=": ("equal",), ">": ("shift", "dot"),
        }
        for ch in value:
            if ch in special:
                self.key(*special[ch])
            elif ch.isascii() and ch.isalnum():
                self.key(*(("shift", ch.lower()) if ch.isupper() else (ch,)))
            else:
                raise ValueError(f"unsupported test character {ch!r}")

    def move(self, x, y):
        if not (0 <= x < MODE[0] and 0 <= y < MODE[1]):
            raise ValueError("test pointer outside the guest surface")
        self.qmp.call("input-send-event", events=[
            dict(type="abs", data=dict(axis=axis, value=round(v * 32767 / limit)))
            for axis, v, limit in (("x", x, MODE[0]), ("y", y, MODE[1]))
        ])
        time.sleep(.2)

    def click(self, x, y, twice=False):
        self.move(x, y)
        for down in [True, False] * (2 if twice else 1):
            self.qmp.call("input-send-event", events=[
                dict(type="btn", data=dict(button="left", down=down))
            ])
            if not twice:
                time.sleep(.18)
