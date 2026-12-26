"""Optional synthetic handset sensors. This module never reads a host sensor."""
from collections import deque
import math
import struct
import threading
import zlib

try:
    from orbita_port import Channel
except ModuleNotFoundError:
    from scripts.orbita_port import Channel


POSES = {
    "portrait": (0, 1000, 0),
    "left": (-1000, 0, 0),
    "right": (1000, 0, 0),
    "desk": (0, 0, 1000),
    "night": (0, 1000, 0),
}
# Field order is the mask bit index. Locations have no default.
CHANNELS = {
    "accel": (10, "hhh", -16000, 16000),
    "gyro": (16, "hhh", -20000, 20000),
    "magnetic": (22, "hhh", -20000, 20000),
    "light": (28, "I", 0, 250000),
    "proximity": (32, "H", 0, 30000),
    "temperature": (34, "h", -800, 1200),
    "pressure": (36, "I", 10000, 120000),
    "humidity": (40, "H", 0, 1000),
    "steps": (44, "I", 0, 1000000000),
}
BUTTONS = {"lock": 1, "up": 2, "down": 3}


def baseline(mode):
    return {"accel": POSES[mode], "gyro": (0, 0, 0), "magnetic": (175, 314, -190),
            "light": (3 if mode == "night" else 430,), "proximity": (900,),
            "temperature": (218,), "humidity": (465,), "pressure": (101325,),
            "steps": (0,)}


def limited(value, low, high):
    if not low <= value <= high:
        raise ValueError("out of range")
    return value


def change(data, name, args):
    if name == "pose" and len(args) == 1 and args[0] in POSES:
        data["accel"] = POSES[args[0]]
    elif name == "location" and args == ["off"]:
        data.pop("location", None)
    elif name == "location" and len(args) == 3:
        lat, lon = limited(float(args[0]), -90, 90), limited(float(args[1]), -180, 180)
        altitude = limited(int(args[2]), -12000, 200000)
        data["location"] = (round(lat * 1e6), round(lon * 1e6), altitude)
    elif name == "tilt" and len(args) == 2:
        x = math.radians(limited(int(args[0]), -180, 180))
        z = math.radians(limited(int(args[1]), -90, 90))
        k = 1000 * math.cos(z)
        data["accel"] = (round(k * math.sin(x)), round(k * math.cos(x)), round(1000 * math.sin(z)))
    elif name in CHANNELS:
        _, fmt, low, high = CHANNELS[name]
        if len(args) != len(fmt):
            raise ValueError("wrong size")
        data[name] = tuple(limited(int(arg), low, high) for arg in args)
    else:
        raise ValueError("unknown setting")


class Sensors(Channel):
    """One sensor record per guest request, with a bounded independent key FIFO."""

    def __init__(self, mode="portrait"):
        super().__init__("sensors", "sensor", 2, "org.orbita.sensors.v1")
        self.lock = threading.Lock()
        self.data = baseline(mode)
        self.buttons = deque(maxlen=16)
        self.ticket = 0
        self.count = 0

    def update(self, command):
        """Apply one setting atomically. Invalid commands have no effect."""
        if not 1 <= len(command) <= 128 or not command.isascii():
            return False
        fields = command.split()
        if not fields:
            return False
        name, args = fields[0], fields[1:]
        with self.lock:
            if name in ("reset", "none") and not args:
                self.data = {} if name == "none" else baseline("portrait")
                self.buttons.clear()
            elif name == "button" and len(args) == 1 and args[0] in BUTTONS:
                if len(self.buttons) >= self.buttons.maxlen:
                    return False
                self.buttons.append(BUTTONS[args[0]])
            else:
                try:
                    change(self.data, name, args)
                except (OverflowError, ValueError):
                    return False
        return True

    def reply(self, request):
        magic, sequence = struct.unpack("<4sI", request)
        if magic != b"OSQ1" or not sequence:
            raise ValueError("invalid sensor request")
        packet = bytearray(64)
        mask = 0
        with self.lock:
            for i, (name, (offset, fmt, _, _)) in enumerate(CHANNELS.items()):
                if name in self.data:
                    struct.pack_into("<" + fmt, packet, offset, *self.data[name])
                    mask |= 1 << i
            if "location" in self.data:
                struct.pack_into("<iii", packet, 48, *self.data["location"])
                mask |= 1 << 9
            if self.buttons:
                self.ticket = (self.ticket + 1) & 255
                packet[42], packet[43] = self.ticket, self.buttons.popleft()
            self.count += 1
        struct.pack_into("<4sIH", packet, 0, b"OSN1", sequence, mask)
        struct.pack_into("<I", packet, 60, zlib.crc32(packet[:60]))
        return packet

    def serve(self, port):
        while True:
            request = bytearray()
            while len(request) < 8:
                piece = port.read(8 - len(request))
                if not piece:
                    return
                request.extend(piece)
            reply = memoryview(self.reply(request))
            while reply:
                n = port.write(reply)
                if not n:
                    raise BrokenPipeError("sensor channel closed")
                reply = reply[n:]
            port.flush()
