"""In-memory Ethernet link for testing native desktop TCP without external traffic.

Only QEMU and this fixture share the socketpair. The guest receives a router
through DHCP. Its unicast TCP flows terminate in this process. Do not speak
any application protocol or write packet contents or destinations to disk.
"""
import contextlib
from pathlib import Path
import runpy
import socket
import struct
import threading

wire = runpy.run_path(str(Path(__file__).with_name("orbita-fd-peer.py")))
checksum = wire["checksum"]
GATEWAY = wire["GATEWAY"]
MAC = wire["MAC"]
ADDRESS = bytes((10, 0, 2, 15))
BROADCAST = b"\xff" * 4
MASK = (1 << 32) - 1
COOKIE = bytes.fromhex("63825363")


def ipv4(mac, src, dst, kind, body):
    header = struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + len(body), 1, 0, 64, kind, 0, src, dst)
    return (mac + MAC + b"\x08\x00" + header[:10] + struct.pack("!H", checksum(header))
            + header[12:] + body)


def pseudo(src, dst, protocol, length):
    return src + dst + struct.pack("!BBH", 0, protocol, length)


def lease(mac, datagram):
    if (len(datagram) < 251 or datagram[:4] != b"\x00\x44\x00\x43"
            or int.from_bytes(datagram[4:6], "big") != len(datagram)):
        return None
    request = datagram[8:]
    if (request[:3] != b"\x01\x01\x06" or request[28:34] != mac
            or request[236:242] != COOKIE + b"\x35\x01" or request[242] not in (1, 3)):
        return None
    kind = 2 if request[242] == 1 else 5
    response = bytearray(300)
    response[:3] = b"\x02\x01\x06"
    response[4:8] = request[4:8]
    response[16:24] = ADDRESS + GATEWAY
    response[28:34] = mac
    options = (COOKIE + bytes((53, 1, kind, 54, 4)) + GATEWAY
               + b"\x01\x04\xff\xff\xff\x00\x03\x04" + GATEWAY
               + b"\x33\x04\x00\x00\x0e\x10\xff")
    response[236:236 + len(options)] = options
    header = struct.pack("!HHHH", 67, 68, 8 + len(response), 0)
    return ipv4(b"\xff" * 6, GATEWAY, BROADCAST, 17, header + response)


class Peer:
    """A receive-only local endpoint. The only responses are transport acknowledgements."""
    def __init__(self, *, clock=None):
        self.clock = clock
        self.flows = {}
        self.totals = {"syn": 0, "established": 0, "data": 0}
        if clock is not None:
            self.totals.update(first_syn_ns=0, first_data_ns=0, attempts=0, leases=0)

    def answer(self, frame):
        if not 14 <= len(frame) <= 1518:
            return None
        if frame[12:14] == b"\x08\x06":
            return wire["answer"](frame)
        if frame[12:15] != b"\x08\x00\x45" or len(frame) < 34:
            return None
        ip = frame[14:34]
        count = int.from_bytes(ip[2:4], "big")
        if (count < 20 or count > len(frame) - 14 or checksum(ip)
                or int.from_bytes(ip[6:8], "big") & 0x3fff):
            return None
        payload = frame[34:14 + count]
        mac = frame[6:12]
        if ip[9] == 17:
            reply = lease(mac, payload)
            if self.clock is not None and reply is not None and reply[42 + 242] == 5:
                self.totals["leases"] += 1
            return reply
        src, dst = ip[12:16], ip[16:20]
        if (ip[9] != 6 or src != ADDRESS or len(payload) < 20 or frame[:6] != MAC
                or checksum(pseudo(src, dst, 6, len(payload)) + payload)):
            return None
        client, port, seq, ack, off, flags = struct.unpack_from("!HHIIBB", payload)
        size = (off >> 4) * 4
        if not 20 <= size <= len(payload) or port not in (80, 443, 5222):
            return None
        key = (dst, port, client)
        if flags & 4:
            self.flows.pop(key, None)
            return None
        if flags & 2 and not flags & 16:
            if self.clock is not None:
                if not self.totals["attempts"]:
                    self.totals["first_syn_ns"] = self.clock()
                self.totals["attempts"] += 1
            if key not in self.flows:
                if len(self.flows) >= 128:
                    return None
                self.totals["syn"] += 1
                self.flows[key] = [(seq + 1) & MASK, 1024 * self.totals["syn"], False]
            flow = self.flows[key]
            tx, result = flow[1], 0x12
        else:
            flow = self.flows.get(key)
            if not flow or not flags & 16 or ack != flow[1] + 1:
                return None
            if not flow[2]:
                flow[2] = True
                self.totals["established"] += 1
            if size == len(payload) and not flags & 1:
                return None
            if seq == flow[0]:
                n = len(payload) - size
                if self.clock is not None and n and not self.totals["data"]:
                    self.totals["first_data_ns"] = self.clock()
                self.totals["data"] += n
                flow[0] = (seq + n + (flags & 1)) & MASK
            tx, result = ack, 0x10
            if flags & 1:
                result |= 1
                del self.flows[key]
        body = struct.pack("!HHIIBBHHH", port, client, tx, flow[0], 80, result, 32768, 0, 0)
        check = checksum(pseudo(dst, src, 6, len(body)) + body)
        return ipv4(mac, dst, src, 6, body[:16] + struct.pack("!H", check) + body[18:])

    def serve(self, channel):
        with channel.makefile("rb") as stream:
            for _ in range(50000):
                prefix = stream.read(4)
                size = int.from_bytes(prefix, "big")
                if len(prefix) != 4 or not 14 <= size <= 1518:
                    break
                frame = stream.read(size)
                if len(frame) != size:
                    break
                reply = self.answer(frame)
                if reply is not None:
                    channel.sendall(struct.pack("!I", len(reply)) + reply)


@contextlib.contextmanager
def isolated(*, clock=None):
    """Hand a single connected descriptor to QEMU. No host IP sockets are opened."""
    peer = Peer(clock=clock)
    host, guest = socket.socketpair()
    with host, guest:
        errors = []

        def exchange():
            try:
                peer.serve(host)
            except (BrokenPipeError, ConnectionResetError):
                pass
            except Exception as error:
                errors.append(error)

        worker = threading.Thread(target=exchange, daemon=True)
        worker.start()
        try:
            yield guest.fileno(), peer.totals
        finally:
            guest.close()
            with contextlib.suppress(OSError):
                host.shutdown(socket.SHUT_RDWR)
            worker.join(timeout=3)
            if worker.is_alive():
                raise RuntimeError("local Ethernet fixture did not terminate")
            if errors:
                raise errors[0]
