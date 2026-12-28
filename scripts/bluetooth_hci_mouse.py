"""Private H4 controller and HID-over-GATT mouse for the Orbita test kit.

No radio, real pairing, socket listener, OS Bluetooth API or host input.
Commands and link-layer messages follow Bluetooth Core (HCI and ATT).
Only the named unencrypted simulation profile uses this peripheral.
"""
import socket
import struct

from usb_hid_receiver import POINTER

PORT = "org.orbita.lab.hci.h4.mouse.v1"
ADDRESS = bytes.fromhex("69 00 00 00 00 02")
HANDLE = 0x2C
NAME = "Orbita Lab"
HID_DATA = bytes.fromhex("02 01 06 03 03 12 18 03 19 c2 03")
DONE = bytes.fromhex("04 13 05 01 2c 00 01 00")
DISCONNECT = bytes.fromhex("04 05 04 00 2c 00 13")
SUBSCRIBED = bytes.fromhex("12 0a 00 01 00")


def event(code, payload):
    return bytes((4, code, len(payload))) + payload


def command(opcode, data=b""):
    return struct.pack("<BHB", 1, opcode, len(data)) + data


def complete(opcode, payload=b""):
    return event(0x0e, struct.pack("<BHB", 1, opcode, 0) + payload)


def attribute(data, *, from_host=False):
    if not 1 <= len(data) <= 23:
        raise ValueError("invalid ATT length")
    handle = HANDLE if from_host else HANDLE | 0x2000
    return struct.pack("<BHHHH", 2, handle, len(data) + 4, len(data), 4) + data


def acl_frames(data, *, fragmented):
    """Encode one inbound ATT PDU, optionally in 7-byte LE ACL fragments."""
    full = attribute(data)
    if not fragmented or len(full) <= 5 + 7:
        return [full]
    # Strip only H4 and HCI. The L2CAP header is part of the first chunk.
    pdu = full[5:]
    frames = []
    for start in range(0, len(pdu), 7):
        part = pdu[start:start + 7]
        flags = 0x1000 if start else 0x2000
        frames.append(struct.pack("<BHH", 2, HANDLE | flags, len(part)) + part)
    return frames


def advertisement(address, appearance):
    data = (HID_DATA[:-2] + struct.pack("<H", appearance)
            + bytes([len(NAME) + 1, 9]) + NAME.encode("ascii"))
    return event(0x3e, bytes([2, 1, 0, 0]) + address + bytes([len(data)]) + data + b"\xd8")


def discover():
    """A wrong address and then a wrong appearance precede the requested peer."""
    for opcode, body, reply in (
        (0x0c03, b"", b""),
        (0x0c01, bytes.fromhex("10 00 00 00 00 00 00 20"), b""),
        (0x2001, bytes.fromhex("03 00 00 00 00 00 00 00"), b""),
        (0x2002, b"", bytes.fromhex("1b 00 01")),
        (0x200b, bytes.fromhex("00 10 00 10 00 00 00"), b""),
    ):
        yield command(opcode, body), complete(opcode, reply)
    yield (command(0x200c, b"\x01\x01"),
           complete(0x200c) + advertisement(bytes(6), 0x03c2)
           + advertisement(ADDRESS, 0x03c1) + advertisement(ADDRESS, 0x03c2))
    yield command(0x200c, b"\x00\x00"), complete(0x200c)
    connect = (bytes.fromhex("10 00 10 00 00 00") + ADDRESS
               + bytes.fromhex("00 18 00 28 00 00 00 f4 01 00 00 00 00"))
    connection = (bytes.fromhex("01 00 2c 00 00 00") + ADDRESS
                  + bytes.fromhex("18 00 00 00 f4 01 04"))
    yield command(0x200d, connect), event(0x0f, bytes.fromhex("00 01 0d 20")) + event(0x3e, connection)


def attributes(deny=False):
    # HID service [5..11]. The Report Map includes a vendor report and
    # a mouse with signed 16-bit axes. Report ID 7 lives in descriptor 11.
    yield bytes.fromhex("06 01 00 ff ff 00 28 12 18"), bytes.fromhex("07 05 00 0b 00")
    yield bytes.fromhex("08 06 00 0b 00 03 28"), bytes.fromhex(
        "09 07 06 00 02 07 00 4b 2a 08 00 12 09 00 4d 2a")
    yield bytes.fromhex("08 0a 00 0b 00 03 28"), bytes.fromhex("01 08 0a 00 0a")
    if deny:
        yield bytes.fromhex("0a 07 00"), bytes.fromhex("01 0a 07 00 05")
        return
    yield bytes.fromhex("0a 07 00"), b"\x0b" + POINTER[:22]
    for offset in range(22, len(POINTER) + 1, 22):
        yield struct.pack("<BHH", 12, 7, offset), b"\x0d" + POINTER[offset:offset + 22]
    yield bytes.fromhex("04 0a 00 0b 00"), bytes.fromhex("05 01 0a 00 02 29 0b 00 08 29")
    yield bytes.fromhex("0a 0b 00"), bytes.fromhex("0b 07 01")
    yield SUBSCRIBED, b"\x13"


def dialogue(deny, *, fragmented=False):
    yield from discover()
    for query, response in attributes(deny):
        frames = acl_frames(response, fragmented=fragmented)
        # Returning the outbound credit mid-reply must not cause a second
        # ATT request until the last continuation has arrived.
        frames.insert(1 if len(frames) > 1 else 0, DONE)
        yield attribute(query, from_host=True), b"".join(frames)


class Controller:
    def __init__(self, *, fragmented=False):
        self.fragmented = fragmented
        self.host, self.child = socket.socketpair(socket.AF_UNIX, socket.SOCK_STREAM)
        self.host.settimeout(100)
        self.ready = False

    def close(self):
        self.ready = False
        self.child.close()
        self.host.close()

    def serve(self, deny=False):
        self.child.close()
        for i, (expected, reply) in enumerate(dialogue(deny, fragmented=self.fragmented)):
            received = bytearray()
            while len(received) < len(expected):
                packet = self.host.recv(len(expected) - len(received))
                if not packet:
                    raise EOFError("H4 peer closed during discovery")
                received.extend(packet)
            if received != expected:
                raise AssertionError(f"unexpected guest HCI or ATT request at step {i}")
            self.host.sendall(reply)
        self.ready = not deny
        print(f"Virtual controller verified {i + 1} guest command and attribute requests", flush=True)

    def move(self, dx=0, dy=0, left=False, wheel=0, *, handle=9):
        if not self.ready:
            raise RuntimeError("no active HID subscription")
        # No report ID in the value. HID-over-GATT selects it via the
        # Report Reference descriptor that the guest read from handle 11.
        report = struct.pack("<BHBBhhbb", 27, handle, int(left), 0x11, dx, dy, wheel, 0)
        self.host.sendall(b"".join(acl_frames(report, fragmented=self.fragmented)))

    def disconnect(self):
        self.ready = False
        self.host.sendall(DISCONNECT)
