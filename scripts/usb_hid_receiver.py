"""A synthetic composite HID receiver on a private QEMU usbredir socket pair.

No USB passthrough, external socket or host device. Interface 0 is a boot
keyboard which refuses SET_PROTOCOL. Interface 1 has no boot subclass, a
vendor report and relative 16-bit motion or signed 12-bit packed axes with
a separate button report. A 6KRO keyboard can share the same pipe on ID 13.
The pen profile sends absolute Digitizers / Pen reports on ID 14.
"""
import socket
import struct
import threading

# usbredir protocol 0.15, little endian, no bulk streams in this device.
HELLO, CONNECT, DISCONNECT, RESET, INTERFACES, ENDPOINTS = range(6)
SET_CONFIG, GET_CONFIG, CONFIG_STATUS = 6, 7, 8
START_INTERRUPT, STOP_INTERRUPT, INTERRUPT_STATUS = 15, 16, 17
CANCEL, CONTROL, INTERRUPT = 21, 100, 103
CAPS = (1 << 0) | (1 << 1) | (1 << 4) | (1 << 5) | (1 << 6)
CONTROL_HEADER = struct.Struct("<BBBBHHH")
DEVICE = struct.pack("<BBHBBBBHHHBBBB", 18, 1, 0x0200, 0, 0, 0, 64, 0x1209, 0x0069, 0x0100, 0, 0, 0, 1)
KEYBOARD = bytes.fromhex("""
    05 01 09 06 a1 01 05 07 19 e0 29 e7 15 00 25 01 75 01 95 08 81 02
    75 08 95 01 81 03 19 00 29 65 15 00 25 65 75 08 95 06 81 00 c0
""")
# Same layout as the parser test in orbita-hw/src/usb_hid/mouse/tests.rs.
POINTER = bytes.fromhex("""
    06 00 ff 09 01 a1 01 85 01 75 08 95 10 81 02 c0
    05 01 09 02 a1 01 85 07 09 01 a1 00 05 09 19 01 29 05
    15 00 25 01 75 01 95 05 81 02 75 03 95 01 81 03 75 08 95 01 81 03
    05 01 09 30 09 31 16 01 80 26 ff 7f 75 10 95 02 81 06
    09 38 15 81 25 7f 75 08 95 01 81 06 05 0c 0a 38 02 81 06 c0 c0
""")


# ID 11 has an opaque 32-bit vendor field followed by Y and X. Buttons
# are carried by ID 12 only. Motion must preserve held buttons from ID 12.
PACKED_POINTER = bytes.fromhex("""
    06 00 ff 09 01 a1 01 85 01 75 08 95 10 81 02 c0
    05 01 09 02 a1 01 85 0b 09 01 a1 00
    06 00 ff 09 10 75 20 95 01 81 02
    05 01 09 31 09 30 16 00 f8 26 ff 07 75 0c 95 02 81 06
    85 0c 05 09 19 01 29 05 15 00 25 01 75 01 95 05 81 02
    75 03 95 01 81 03 c0 c0
""")


# Report ID 13 precedes a standard keyboard payload on the same EP 0x82.
COMBO_POINTER = PACKED_POINTER + KEYBOARD[:6] + bytes([0x85, 13]) + KEYBOARD[6:]


# Stylus with tip, barrel, invert, eraser, in-range and second barrel.
# Absolute X 0..15352, Y 0..17264, signed X/Y tilt and 12-bit tip pressure
# stored in a 16-bit field. Corresponds to usb_hid/mouse/pen/tests.rs.
PEN = bytes.fromhex("""
    05 0d 09 02 a1 01 85 0e 09 20 a1 00
    09 42 09 44 09 3c 09 45 09 32 09 5a 15 00 25 01 75 01 95 06 81 02
    75 02 95 01 81 03 05 01 09 30 26 f8 3b 75 10 81 02 09 31 26 70 43 81 02
    05 0d 09 3d 09 3e 15 a6 25 5a 75 08 95 02 81 02
    09 30 15 00 26 ff 0f 75 10 95 01 81 02 c0 c0
""")


def packed_report(dx, dy, left):
    if not -2048 <= dx <= 2047 or not -2048 <= dy <= 2047:
        raise ValueError("movement outside signed 12-bit range")
    if dx == dy == 0:
        return bytes([12, int(left)])
    axes = ((dx & 4095) << 12) | (dy & 4095)
    return bytes.fromhex("0b ff 11 7f a5") + axes.to_bytes(3, "little")


def configuration(pointer=POINTER):
    data = bytearray()
    for index, layout in enumerate((KEYBOARD, pointer)):
        boot = int(index == 0)
        data.extend((9, 4, index, 0, 1, 3, boot, boot, 0))
        data.extend(struct.pack("<BBHBBBH", 9, 0x21, 0x0111, 0, 1, 0x22, len(layout)))
        data.extend(struct.pack("<BBBBHB", 7, 5, 0x81 + index, 3, 8 if boot else 64, 1))
    return struct.pack("<BBHBBBBB", 9, 2, 9 + len(data), 2, 1, 0, 0x80, 50) + data


def endpoints():
    types, intervals, interfaces = bytearray([255] * 32), bytearray(32), bytearray(32)
    sizes = [0] * 32
    for number in (0, 16):  # EP0 OUT and IN
        types[number] = 0
        sizes[number] = 64
    for number in (17, 18):
        types[number], intervals[number] = 3, 1
        interfaces[number] = number - 17
        sizes[number] = 8 if number == 17 else 64
    return types + intervals + interfaces + struct.pack("<32H", *sizes) + bytes(32 * 4)


class Receiver:
    def __init__(self, *, packed=False, combo=False, high_speed=False, unreadable_keys=False, pen=False):
        if pen and (packed or combo):
            raise ValueError("incompatible pointer profiles")
        self.pen = pen
        self.position = (960, 540)
        self.speed = 2 if high_speed else 1  # usbredir: High Speed or Full Speed
        self.unreadable_keys = unreadable_keys
        self.combo = combo
        self.packed = packed or combo
        self.pointer = COMBO_POINTER if combo else PACKED_POINTER if packed else POINTER
        if pen:
            self.pointer = PEN
        self.host, self.child = socket.socketpair(socket.AF_UNIX, socket.SOCK_STREAM)
        self.lock = threading.Lock()
        self.ready = threading.Event()
        self.interrupt = threading.Event()
        self.thread = threading.Thread(target=self.serve, daemon=True)
        self.configuration = 0
        self.failure = None

    def start(self):
        # Popen inherited a copy of this end of the pair.
        self.child.close()
        self.thread.start()

    def close(self):
        self.child.close()
        self.host.close()
        if self.thread.ident is not None:
            self.thread.join(2)
        if self.failure:
            raise RuntimeError("synthetic receiver failed") from self.failure

    def attach(self):
        if not self.ready.wait(5):
            raise RuntimeError("no QEMU usbredir handshake") from self.failure
        self.send(INTERFACES, struct.pack("<I32s32s32s32s", 2, b"\0\1", b"\3\3", b"\1\0", b"\1\0"))
        self.send(ENDPOINTS, endpoints())
        self.send(CONNECT, struct.pack("<BBBBHHH", self.speed, 0, 0, 0, 0x1209, 0x0069, 0x0100))

    def report(self, dx=0, dy=0, left=False, vendor=False, leave=False, *, pressure=None):
        if pressure is not None and (not self.pen or not left or vendor or leave
                                     or type(pressure) is not int or not 0 <= pressure <= 4095):
            raise ValueError("pressure needs a contacting pen and a 12-bit reading")
        if leave and (not self.pen or vendor or dx or dy or left):
            raise ValueError("expected a dedicated pen proximity-loss report")
        if not self.interrupt.wait(5):
            raise RuntimeError("guest did not start mouse interrupt endpoint") from self.failure
        if vendor:
            data = b"\x01" + bytes([0x7f] * 16)
        elif leave:
            # Stale tip and undefined axes must only release the pen.
            data = struct.pack("<BBHHbbH", 14, 1, 65535, 65535, 0, 0, 65535)
        elif self.pen:
            # Move commands are screen-space deltas. Only absolute values
            # scaled to the declared device ranges travel over the USB wire.
            x, y = self.position[0] + dx, self.position[1] + dy
            if not 0 <= x < 1920 or not 0 <= y < 1080:
                raise ValueError("pen outside the test canvas")
            self.position = x, y
            raw = (2048 if left else 0) if pressure is None else pressure
            data = struct.pack("<BBHHbbH", 14, 16 | int(left), x * 8, y * 16, 90, -90, raw)
        elif self.packed:
            data = packed_report(dx, dy, left)
        else:
            data = struct.pack("<BBBhhbb", 7, left, 0x11, dx, dy, 0, 0)
        self.send(INTERRUPT, struct.pack("<BBH", 0x82, 0, len(data)) + data)

    def keyboard(self, modifiers=0, key=0):
        if not self.combo or not 0 <= modifiers <= 255 or (key != 0 and not 4 <= key <= 0x65):
            raise ValueError("unsupported receiver keyboard payload")
        if not self.interrupt.wait(5):
            raise RuntimeError("guest did not start combo interrupt endpoint") from self.failure
        data = bytes((13, modifiers, 0, key, 0, 0, 0, 0, 0))
        self.send(INTERRUPT, struct.pack("<BBH", 0x82, 0, len(data)) + data)

    def send(self, kind, data, tag=0):
        with self.lock:
            header = "<III" if kind == HELLO else "<IIQ"
            self.host.sendall(struct.pack(header, kind, len(data), tag) + data)

    def read(self, count):
        buf = bytearray()
        if count > 65536:
            raise ValueError("oversized usbredir test frame")
        while len(buf) < count:
            part = self.host.recv(count - len(buf))
            if not part:
                raise EOFError
            buf.extend(part)
        return buf

    def serve(self):
        try:
            self.send(HELLO, struct.pack("<64sI", b"Orbita HID fixture", CAPS))
            kind, count, _ = struct.unpack("<III", self.read(12))
            greeting = self.read(count)
            if kind != HELLO or len(greeting) < 68 or struct.unpack_from("<I", greeting, 64)[0] & CAPS != CAPS:
                raise ValueError("QEMU usbredir capability mismatch")
            self.ready.set()
            while True:
                kind, size, tag = struct.unpack("<IIQ", self.read(16))
                self.handle(kind, tag, self.read(size))
        except (EOFError, ConnectionResetError, BrokenPipeError):
            pass
        except Exception as error:
            self.failure = error

    def handle(self, kind, tag, data):
        if kind == RESET:
            self.configuration = 0
            self.interrupt.clear()
        elif kind in (SET_CONFIG, GET_CONFIG):
            if kind == SET_CONFIG:
                self.configuration = data[0]
            self.send(CONFIG_STATUS, bytes((0, self.configuration)), tag)
        elif kind in (START_INTERRUPT, STOP_INTERRUPT):
            ep = data[0]
            self.send(INTERRUPT_STATUS, bytes((0, ep)), tag)
            if ep == 0x82:
                if kind == START_INTERRUPT:
                    self.interrupt.set()
                else:
                    self.interrupt.clear()
        elif kind == CONTROL:
            ep, request, direction, _, value, index, length = CONTROL_HEADER.unpack_from(data)
            result = None
            if request == 6 and direction == 0x80 and index == 0:
                result = {0x0100: DEVICE, 0x0200: configuration(self.pointer)}.get(value)
            if request == 6 and direction == 0x81 and value == 0x2200:
                result = {0: None if self.unreadable_keys else KEYBOARD, 1: self.pointer}.get(index)
            # STALL unsupported requests, including SET_PROTOCOL for the
            # unrelated keyboard. The guest must recover EP0 before reading
            # the next HID interface.
            payload = b"" if result is None else result[:length]
            header = CONTROL_HEADER.pack(ep, request, direction, 4 if result is None else 0,
                                         value, index, len(payload))
            self.send(CONTROL, header + payload, tag)
        elif kind != CANCEL:
            raise ValueError(f"unexpected usbredir packet {kind}")
