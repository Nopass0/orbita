"""Loopback-only UDP+TCP DNS fixture for resolver tests, not a DNS service."""
from pathlib import Path
import socket
import threading
from sys import argv

PTR6 = "2.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.ip6.arpa"
PTR6_7 = "7.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.ip6.arpa"

state = {"cache_a": 0}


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


def reply(packet, tcp=False):
    question = parse_question(packet)
    if question is None:
        return None
    name, qtype, end = question
    if name.lower().rstrip(".") == "tcp.test" and not tcp:
        # Truncated UDP answer forces the client to retry over TCP.
        return packet[:2] + bytes.fromhex("8380 0001 0000 0000 0000") + packet[12:end]
    data = answer_for(name, qtype)
    if data is None:
        # NXDOMAIN/NODATA is more useful than silence for unknown names.
        return packet[:2] + bytes.fromhex("8183 0001 0000 0000 0000") + packet[12:end]
    header = packet[:2] + bytes.fromhex("8180 0001 0001 0000 0000")
    answer = bytes.fromhex("c00c") + qtype.to_bytes(2, "big") + bytes.fromhex("0001 00000000") \
        + len(data).to_bytes(2, "big") + data
    return header + packet[12:end] + answer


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
