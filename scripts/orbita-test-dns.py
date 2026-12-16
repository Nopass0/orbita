"""Loopback-only UDP+TCP DNS fixture for resolver tests, not a DNS service."""
from pathlib import Path
import socket
import threading
from sys import argv

PTR6 = "2.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.ip6.arpa"
PTR6_7 = "7.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.ip6.arpa"

state = {"cache_a": 0, "negative": {}}
SOA_RDATA = (b"\x01a\x00\x01b\x00" + (1).to_bytes(4, "big") + (2).to_bytes(4, "big") + (3).to_bytes(4, "big") + (4).to_bytes(4, "big") + (30).to_bytes(4, "big"))


def encode_name(name):
    out = bytearray()
    for label in name.split("."):
        if not label:
            continue
        data = label.encode("ascii")
        out.append(len(data))
        out.extend(data)
    out.append(0)
    return bytes(out)


QUERY = bytes.fromhex("0100 0001 0000 0000 0000") + encode_name("orbita.test") + b"\x00\x01\x00\x01"


def answer_for(name, qtype):
    name = name.lower().rstrip(".")
    v4 = lambda *parts: bytes(parts)
    v6 = lambda suffix: bytes.fromhex("20010db8" + "0" * 20 + suffix)
    if name == "orbita.test":
        if qtype == 1:
            return v4(10, 0, 2, 2)
        if qtype == 28:
            return v6("0002")
    if name == "orbita.lab.test":
        if qtype == 1:
            return v4(10, 0, 2, 7)
        if qtype == 28:
            return v6("0007")
    if name == "absolute" and qtype == 1:
        return v4(10, 0, 2, 8)
    if name == "order.test" and qtype == 1:
        return v4(10, 0, 2, 20)
    if name == "order.test.lab.test" and qtype == 1:
        return v4(10, 0, 2, 21)
    if name == "ndots.test" and qtype == 1:
        return v4(10, 0, 2, 22)
    if name == "ndots.test.lab.test" and qtype == 1:
        return v4(10, 0, 2, 23)
    if name == "cache-reset.test":
        state["cache_a"] = 0
        return None
    if name == "cache.test" and qtype == 1:
        state["cache_a"] += 1
        return v4(10, 0, 2, 30 if state["cache_a"] == 1 else 31)
    if name == "tcp.test":
        if qtype == 1:
            return v4(10, 0, 2, 40)
        if qtype == 28:
            return v6("0040")
    if name == "2.2.0.10.in-addr.arpa" and qtype == 12:
        return encode_name("orbita.test")
    if name == PTR6 and qtype == 12:
        return encode_name("orbita.test")
    if name == PTR6_7 and qtype == 12:
        return encode_name("orbita.lab.test")
    return None


def parse_question(packet):
    if len(packet) < 12:
        return None
    at = 12
    labels = []
    while at < len(packet):
        length = packet[at]
        at += 1
        if length == 0:
            break
        if length > 63 or at + length > len(packet):
            return None
        labels.append(packet[at:at + length].decode("ascii", "replace"))
        at += length
    if at + 4 > len(packet):
        return None
    qtype = int.from_bytes(packet[at:at + 2], "big")
    qclass = int.from_bytes(packet[at + 2:at + 4], "big")
    if qclass != 1:
        return None
    return ".".join(labels), qtype, at + 4


def rr(pointer, rtype, ttl, rdata, cls=1):
    return pointer + rtype.to_bytes(2, "big") + cls.to_bytes(2, "big") \
        + ttl.to_bytes(4, "big") + len(rdata).to_bytes(2, "big") + rdata


def parse_edns(packet, end):
    if len(packet) < end + 11 or packet[end] != 0 \
            or int.from_bytes(packet[end + 1:end + 3], "big") != 41:
        return None
    flags = int.from_bytes(packet[end + 7:end + 9], "big")
    rdlen = int.from_bytes(packet[end + 9:end + 11], "big")
    if end + 11 + rdlen > len(packet):
        return None
    options = []
    at = end + 11
    limit = at + rdlen
    while at + 4 <= limit:
        code = int.from_bytes(packet[at:at + 2], "big")
        length = int.from_bytes(packet[at + 2:at + 4], "big")
        at += 4
        if at + length > limit:
            return None
        options.append((code, packet[at:at + length]))
        at += length
    return {"do": bool(flags & 0x8000), "options": options}


def opt_record(flags=0, rdata=b""):
    ttl = (flags & 0xffff).to_bytes(4, "big")
    return b"\x00" + (41).to_bytes(2, "big") + (1232).to_bytes(2, "big") + ttl \
        + len(rdata).to_bytes(2, "big") + rdata


def reply(packet, tcp=False):
    question = parse_question(packet)
    if question is None:
        return None
    name, qtype, end = question
    lower = name.lower().rstrip(".")
    question_bytes = packet[12:end]
    if lower == "tcp.test" and not tcp:
        # Truncated UDP answer forces the client to retry over TCP.
        return packet[:2] + bytes.fromhex("8380 0001 0000 0000 0000") + question_bytes
    edns = parse_edns(packet, end)
    if lower == "dnssec-edns.test":
        if qtype == 1:
            has_cookie = edns is not None and any(code == 10 and len(data) == 8 for code, data in edns["options"])
            if edns is None or not edns["do"] or not has_cookie:
                return packet[:2] + bytes.fromhex("8183 0001 0000 0000 0000") + question_bytes
            answer = rr(b"\xc0\x0c", 1, 60, bytes((10, 0, 2, 55)))
            rrsig = (1).to_bytes(2, "big") + bytes((8, 2)) + (60).to_bytes(4, "big") \
                + (100).to_bytes(4, "big") + (50).to_bytes(4, "big") + (0x1234).to_bytes(2, "big") \
                + encode_name("orbita.test") + b"\xaa\xbb\xcc\xdd"
            signature = rr(b"\xc0\x0c", 46, 60, rrsig)
            opt = opt_record(0x8000, (3).to_bytes(2, "big") + (3).to_bytes(2, "big") + b"abc")
            header = packet[:2] + bytes.fromhex("8180 0001 0002 0000 0001")
            return header + question_bytes + answer + signature + opt
        header = packet[:2] + bytes.fromhex("8180 0001 0000 0000 0001")
        return header + question_bytes + opt_record(0x8000)
    if lower == "neg-cache-reset.test":
        state["negative"].clear()
        return packet[:2] + bytes.fromhex("8183 0001 0000 0000 0000") + question_bytes
    if lower in ("negcache.test", "negdata.test"):
        key = (lower, qtype)
        count = state["negative"].get(key, 0)
        state["negative"][key] = count + 1
        if count == 0:
            soa = rr(b"\xc0\x0c", 6, 120, SOA_RDATA)
            if lower == "negcache.test":
                header = packet[:2] + bytes.fromhex("8183 0001 0000 0001 0000")
            else:
                header = packet[:2] + bytes.fromhex("8180 0001 0000 0001 0000")
            return header + question_bytes + soa
        if qtype == 1:
            data = bytes((10, 0, 2, 99))
        elif qtype == 28:
            data = bytes((32, 1, 13, 184, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 99))
        else:
            data = None
        if data is None:
            return packet[:2] + bytes.fromhex("8180 0001 0000 0000 0000") + question_bytes
        header = packet[:2] + bytes.fromhex("8180 0001 0001 0000 0000")
        return header + question_bytes + rr(b"\xc0\x0c", qtype, 0, data)
    data = answer_for(name, qtype)
    if data is None:
        # NXDOMAIN/NODATA is more useful than silence for unknown names.
        return packet[:2] + bytes.fromhex("8183 0001 0000 0000 0000") + question_bytes
    header = packet[:2] + bytes.fromhex("8180 0001 0001 0000 0000")
    answer = rr(b"\xc0\x0c", qtype, 0, data)
    return header + question_bytes + answer


def recv_exact(conn, size):
    data = bytearray()
    while len(data) < size:
        chunk = conn.recv(size - len(data))
        if not chunk:
            return None
        data.extend(chunk)
    return bytes(data)


def tcp_serve(port, ready_event):
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as server:
        server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        server.bind(("127.0.0.1", port))
        server.listen(4)
        server.settimeout(0.5)
        ready_event.set()
        while True:
            try:
                conn, _ = server.accept()
            except socket.timeout:
                continue
            except OSError:
                return
            with conn:
                conn.settimeout(2.0)
                try:
                    header = recv_exact(conn, 2)
                    if header is None:
                        continue
                    size = int.from_bytes(header, "big")
                    if size > 4096:
                        continue
                    packet = recv_exact(conn, size)
                    if packet is None:
                        continue
                    response = reply(packet, tcp=True)
                    if response is not None:
                        conn.sendall(len(response).to_bytes(2, "big") + response)
                except OSError:
                    continue


def serve(port, ready):
    """Answer repeated A/AAAA/PTR queries over UDP and TCP on localhost."""
    tcp_ready = threading.Event()
    threading.Thread(target=tcp_serve, args=(port, tcp_ready), daemon=True).start()
    if not tcp_ready.wait(5):
        raise RuntimeError("TCP DNS fixture did not bind")
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as server:
        server.bind(("127.0.0.1", port))
        server.settimeout(0.5)
        Path(ready).touch(exist_ok=False)
        while True:
            try:
                request, sender = server.recvfrom(2048)
            except socket.timeout:
                # Stay alive for the while guest boots and runs both ring modes;
                # the test harness terminates this process after the run.
                continue
            response = reply(request)
            if response is None:
                continue
            server.sendto(response, sender)


if __name__ == "__main__":
    serve(int(argv[1]), argv[2])
