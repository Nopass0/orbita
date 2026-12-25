"""A short-lived QMP client for named actions in one VM."""
import json
from pathlib import Path
import re
import socket
import stat
import time


class Monitor:
    def __init__(self, folder, timeout=4):
        self.folder = Path(folder)
        self.timeout = timeout
        self.client = None
        self.channel = None

    def __enter__(self):
        path = self.folder / "qmp.sock"
        if not stat.S_ISSOCK(path.lstat().st_mode):
            raise ValueError("No QMP socket for this VM")
        self.client = socket.socket(socket.AF_UNIX)
        try:
            self.client.settimeout(self.timeout)
            self.client.connect(str(path))
            self.channel = self.client.makefile("rwb", buffering=0)
            if "QMP" not in self.read():
                raise ValueError("Not a QMP endpoint")
            self.call("qmp_capabilities")
            return self
        except BaseException:
            self.__exit__()
            raise

    def __exit__(self, *_):
        if self.channel:
            self.channel.close()
        if self.client:
            self.client.close()

    def read(self):
        line = self.channel.readline(64 * 1024)
        if not line or not line.endswith(b"\n"):
            raise ValueError("QMP response missing or oversized")
        response = json.loads(line)
        if not isinstance(response, dict):
            raise ValueError("Expected QMP object")
        return response

    def call(self, command, **args):
        message = {"execute": command, "arguments": args}
        self.client.sendall(json.dumps(message).encode("ascii") + b"\r\n")
        for _ in range(64):
            result = self.read()
            if "return" in result:
                return result["return"]
            if "error" in result:
                raise ValueError(f"QMP rejected {command}")
        raise ValueError("QMP reply not found")

    def pointer(self, x, y, down=None):
        events = [{"type": "abs", "data": {"axis": axis, "value": value}}
                  for axis, value in (("x", x), ("y", y))]
        if down is not None:
            events.append({"type": "btn", "data": {"button": "left", "down": down}})
        self.call("input-send-event", events=events)


def point(values, width, height):
    x, y = map(int, values)
    if not 0 <= x < width or not 0 <= y < height:
        raise ValueError("Pointer outside display")
    return round(x * 32767 / (width - 1)), round(y * 32767 / (height - 1))


def validate(words, kind):
    if not words:
        raise ValueError("Expected QMP action")
    op, *params = words
    if op in ("status", "pause", "resume", "screenshot") and not params:
        return op, ()
    if op == "key" and 1 <= len(params) <= 4 and all(
            re.fullmatch("[a-z0-9_-]{1,18}", key) for key in params):
        return op, params
    if op in ("tap", "hold", "swipe"):
        count = 4 if op == "swipe" else 2
        if kind != "desktop" and len(params) == count:
            width, height = 480, 1040
        elif len(params) == count + 2:
            width, height = map(int, params[-2:])
            if not (2 <= width <= 8192 and 2 <= height <= 8192):
                raise ValueError("Invalid display size")
        else:
            raise ValueError("Expected x y [end-x end-y] [width height], include size on desktop")
        first = point(params[:2], width, height)
        last = point(params[2:4], width, height) if count == 4 else first
        return op, (first, last)
    raise ValueError("Expected status, pause, resume, key, tap, hold, swipe or screenshot")


def execute(folder, kind, words):
    op, params = validate(words, kind)
    with Monitor(folder) as qmp:
        if op == "status":
            return qmp.call("query-status")
        if op == "screenshot":
            path = folder / f"screen-{time.time_ns()}.ppm"
            if path.exists() or path.is_symlink():
                raise FileExistsError(path)
            qmp.call("screendump", filename=str(path.absolute()))
            return {"image": str(path)}
        if op == "key":
            qmp.call("send-key", keys=[{"type": "qcode", "data": key} for key in params],
                     **{"hold-time": 80})
        elif op in ("tap", "hold", "swipe"):
            (x, y), (ex, ey) = params
            count = 12 if op == "swipe" else 1
            delay = {"swipe": 0.028, "hold": 1.1, "tap": 0.09}[op]
            qmp.pointer(x, y, True)
            try:
                for step in range(1, count + 1):
                    time.sleep(delay)
                    if count > 1:
                        qmp.pointer(x + (ex - x) * step // count, y + (ey - y) * step // count)
            finally:
                qmp.pointer(ex, ey, False)
        else:
            qmp.call("stop" if op == "pause" else "cont")
    return {"action": op, "ok": True}
