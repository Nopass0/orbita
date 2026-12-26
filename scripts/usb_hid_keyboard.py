"""Synthetic, split-interface keyboard for the private usbredir guest lab."""
import struct
import threading

import usb_hid_receiver as wire

# A boot keyboard on interface 0 fails SET_PROTOCOL. Its Report layout is
# still a valid unnumbered keyboard. Interface 1 carries a 112-key bitset
# with modifiers on ID 9; extra vendor fields and mouse IDs are optional.
NKRO = bytes.fromhex("""
    05 01 09 06 a1 01 85 09
    05 07 19 e0 29 e7 15 00 25 01 75 01 95 08 81 02
    19 04 29 73 95 70 81 02 c0
""")


def bitmap(modifiers=0, usages=()):
    bits = 0
    for usage in usages:
        if not 4 <= usage <= 0x73:
            raise ValueError("key outside bitmap")
        bits |= 1 << (usage - 4)
    return bytes((9, modifiers)) + bits.to_bytes(14, "little")


def chord(ch):
    if "a" <= ch <= "z":
        return 0, 4 + ord(ch) - ord("a")
    return {" ": (0, 0x2c), "\n": (0, 0x28), ">": (2, 0x37), "/": (0, 0x38)}[ch]


class Keyboard(wire.Receiver):
    def __init__(self, *, combo=False):
        super().__init__(packed=combo)
        self.pointer = (wire.PACKED_POINTER if combo else b"") + NKRO
        self.array_ready = threading.Event()
        self.protocol = []

    def handle(self, kind, tag, data):
        if kind == wire.CONTROL:
            _, request, direction, _, value, index, _ = wire.CONTROL_HEADER.unpack_from(data)
            if index == 0:
                if request == 11 and direction == 0x21 and value == 0:
                    self.protocol.append("boot-stall")
                elif request == 6 and direction == 0x81 and value == 0x2200:
                    self.protocol.append("report-layout")
        super().handle(kind, tag, data)
        if kind == wire.START_INTERRUPT and data[0] == 0x81:
            self.array_ready.set()
        if kind == wire.RESET or (kind == wire.STOP_INTERRUPT and data[0] == 0x81):
            self.array_ready.clear()

    def array(self, modifiers=0, key=0):
        if not self.array_ready.wait(5):
            raise RuntimeError("guest did not arm boot interface") from self.failure
        if key and not 4 <= key <= 0x65:
            raise ValueError("key outside array")
        payload = bytes([modifiers, 0, key]) + bytes(5)
        self.send(wire.INTERRUPT, struct.pack("<BBH", 0x81, 0, len(payload)) + payload)

    def bitmap(self, modifiers=0, usages=()):
        if not self.interrupt.wait(5):
            raise RuntimeError("guest did not arm bitmap interface") from self.failure
        payload = bitmap(modifiers, usages)
        self.send(wire.INTERRUPT, struct.pack("<BBH", 0x82, 0, len(payload)) + payload)
