"""Loopback-only UDP fixture for A/AAAA/PTR test queries, not a DNS service."""
from pathlib import Path
import socket
from sys import argv

A = (1, bytes.fromhex("0a000202"))
AAAA = (28, bytes.fromhex("20010db8000000000000000000000002"))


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
    if name == "orbita.test":
        if qtype == A[0]:
            return A[1]
        if qtype == AAAA[0]:
            return AAAA[1]
    if name == "2.2.0.10.in-addr.arpa" and qtype == 12:
        return encode_name("orbita.test")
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


def reply(packet):
    question = parse_question(packet)
    if question is None:
        return None
    name, qtype, end = question
    data = answer_for(name, qtype)
    if data is None:
        # NXDOMAIN/NODATA is more useful than silence for unknown names.
        return packet[:2] + bytes.fromhex("8183 0001 0000 0000 0000") + packet[12:end]
    header = packet[:2] + bytes.fromhex("8180 0001 0001 0000 0000")
    answer = bytes.fromhex("c00c") + qtype.to_bytes(2, "big") + bytes.fromhex("0001 00000000") \
        + len(data).to_bytes(2, "big") + data
    return header + packet[12:end] + answer


def serve(port, ready):
    """Answer repeated A/AAAA/PTR queries on localhost; ignore other traffic."""
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as server:
        server.bind(("127.0.0.1", port))
        server.settimeout(600)
        Path(ready).touch(exist_ok=False)
        answered = 0
        for _ in range(100000):
            try:
                request, sender = server.recvfrom(512)
            except socket.timeout:
                if answered:
                    return
                raise
            response = reply(request)
            if response is None:
                continue
            server.sendto(response, sender)
            answered += 1
            if answered >= 100000:
                return
        if answered == 0:
            raise RuntimeError("no test query within the datagram budget")


if __name__ == "__main__":
    serve(int(argv[1]), argv[2])
