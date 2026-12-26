"""Dedicated USB Bluetooth controller fixture using a private usbredir stream.

The only accepted HCI commands read the local version and supported features.
No physical USB, radio, host Bluetooth stack, network or pairing is involved.
"""
import struct

import usb_hid_receiver as wire

VERSION = bytes.fromhex("0e 0c 01 01 10 00 0c 34 12 0c 77 00 cd ab")
FEATURES = bytes.fromhex("0e 0c 01 03 10 00 00 00 00 00 40 00 00 00")
REFUSED = bytes.fromhex("0e 04 01 01 10 0c")
CLASS = bytes.fromhex("e0 01 01")
DEVICE = bytes.fromhex("12 01 00 02 e0 01 01 40 09 12 70 00 00 01 00 00 00 01")


def configuration():
    return bytes.fromhex("""
        09 02 27 00 01 01 00 80 32
        09 04 00 00 03 e0 01 01 00
        07 05 81 03 08 00 01
        07 05 82 02 40 00 00
        07 05 02 02 40 00 00
    """)


def endpoints():
    types, intervals, interfaces = bytearray([255] * 32), bytearray(32), bytearray(32)
    sizes = [0] * 32
    for ep in (0, 16):
        types[ep], sizes[ep] = 0, 64
    for ep in (2, 18):
        types[ep], sizes[ep] = 2, 64
    types[17], sizes[17], intervals[17] = 3, 8, 1
    return types + intervals + interfaces + struct.pack("<32H", *sizes) + bytes(32 * 4)


class Adapter(wire.Receiver):
    def __init__(self, mode="normal"):
        super().__init__()
        if mode not in ("normal", "refused", "timeout"):
            raise ValueError("unknown response mode")
        self.mode = mode
        self.allow = False
        self.requests = []
        self.packets = []
        self.pending = []

    def attach(self):
        if not self.ready.wait(10):
            raise RuntimeError("missing QEMU usbredir handshake") from self.failure
        self.send(wire.INTERFACES, struct.pack("<I32s32s32s32s", 1, b"\x00", b"\xe0", b"\x01", b"\x01"))
        self.send(wire.ENDPOINTS, endpoints())
        self.send(wire.CONNECT, struct.pack("<BBBBHHH", 1, *CLASS, 0x1209, 0x0070, 0x0100))

    def flush(self):
        while self.pending and self.interrupt.is_set():
            payload, self.pending = self.pending[0], self.pending[1:]
            for offset in range(0, len(payload), 8):
                block = payload[offset:offset+8]
                self.packets.append(len(block))
                self.send(wire.INTERRUPT, struct.pack("<BBH", 0x81, 0, len(block)) + block)

    def query(self, payload):
        if not self.allow:
            raise ValueError("HCI command before explicit approval")
        expected = (b"\x01\x10\0", b"\x03\x10\0")
        pos = len(self.requests)
        if pos >= len(expected) or payload != expected[pos] or (pos and self.mode != "normal"):
            raise ValueError("command outside the local read-only pair")
        self.requests.append(payload)
        if self.mode == "normal":
            self.pending.append((VERSION, FEATURES)[pos])
        elif self.mode == "refused":
            self.pending.append(REFUSED)

    def handle(self, kind, tag, data):
        if kind in (wire.START_INTERRUPT, wire.STOP_INTERRUPT):
            if data[0] != 0x81:
                raise ValueError("unexpected endpoint")
            self.send(wire.INTERRUPT_STATUS, bytes((0, 0x81)), tag)
            if kind == wire.START_INTERRUPT:
                self.interrupt.set()
                self.flush()
            else:
                self.interrupt.clear()
        elif kind == wire.CONTROL:
            ep, request, direction, _, value, index, length = wire.CONTROL_HEADER.unpack_from(data)
            payload = bytes(data[wire.CONTROL_HEADER.size:])
            result = None
            count = 0
            if request == 6 and direction == 0x80 and index == 0:
                result = {0x0100: DEVICE, 0x0200: configuration()}.get(value)
                if result is not None:
                    result = result[:length]
                    count = len(result)
            elif (ep, request, direction, value, index, length) == (0, 0, 0x20, 0, 0, 3):
                self.query(payload)
                count, result = 3, b""
            elif direction == 0x20:
                raise ValueError("unexpected Bluetooth class request")
            header = wire.CONTROL_HEADER.pack(ep, request, direction, 4 if result is None else 0,
                                              value, index, count)
            self.send(wire.CONTROL, header + (result or b""), tag)
            self.flush()
        else:
            if kind == wire.RESET:
                self.allow = False
                self.pending.clear()
            super().handle(kind, tag, data)
