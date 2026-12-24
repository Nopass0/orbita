"""A loopback-only QEMU Ethernet peer for the FD fixture. Never forwards packets."""
from pathlib import Path
import runpy
import socket
import struct
import sys

GATEWAY = bytes((10, 0, 2, 2))
MAC = bytes.fromhex("525400f10002")
DNS_FIXTURE = runpy.run_path(str(Path(__file__).with_name("orbita-test-dns.py")))
DNS = DNS_FIXTURE["reply"]
FIXTURE_NAMES = {
    "orbita.test", "orbita.lab.test", "absolute", "absolute.lab.test",
    "order.test", "order.test.lab.test", "ndots.test", "ndots.test.lab.test",
    "cache-reset.test", "cache.test", "dnssec-edns.test", "neg-cache-reset.test",
    "negcache.test", "negdata.test", "2.2.0.10.in-addr.arpa",
    DNS_FIXTURE["PTR6"], DNS_FIXTURE["PTR6_7"],
}
MAX_FRAME = 1518

def checksum(data):
    if len(data) % 2:
        data += b"\0"
    total = sum(struct.unpack("!" + "H" * (len(data) // 2), data))
    while total >> 16:
        total = (total & 0xffff) + (total >> 16)
    return 0xffff ^ total

def answer(frame):
    if len(frame) < 14:
        return None
    peer, ethertype, data = frame[6:12], frame[12:14], frame[14:]
    if ethertype == b"\x08\x06":
        if (len(data) < 28 or data[:8] != b"\x00\x01\x08\x00\x06\x04\x00\x01"
                or data[8:14] != peer or data[24:28] != GATEWAY):
            return None
        return (peer + MAC + ethertype + data[:7] + b"\x02" + MAC
                + GATEWAY + peer + data[14:18])
    if (ethertype != b"\x08\x00" or len(data) < 28 or data[0] != 0x45
            or data[9] != 17 or data[16:20] != GATEWAY
            or int.from_bytes(data[6:8], "big") & 0x3fff):
        return None
    size = int.from_bytes(data[2:4], "big")
    if not 28 <= size <= len(data):
        return None
    source, port, length = struct.unpack_from("!HHH", data, 20)
    if port != 5399 or length != size - 20:
        return None
    payload = DNS(data[28:size])
    if payload is None:
        return None
    udp = struct.pack("!HHHH", port, source, len(payload) + 8, 0) + payload
    header = bytearray(struct.pack("!BBHHHBBH4s4s", 0x45, 0, len(udp) + 20,
                                   0, 0, 64, 17, 0, GATEWAY, data[12:16]))
    struct.pack_into("!H", header, 10, checksum(header))
    return peer + MAC + ethertype + header + udp

def describe_reply(packet):
    """Classify a fixture answer without logging arbitrary names or payloads."""
    question = DNS_FIXTURE["parse_question"](packet)
    if question is None:
        return None
    name, qtype, _ = question
    name = name.lower()
    if name not in FIXTURE_NAMES:
        name = "<other>"
    rcode = packet[3] & 15
    answers = int.from_bytes(packet[6:8], "big")
    return f"FD_FIXTURE_DNS_DETAIL {name} {qtype} {rcode} {answers}"


def serve(ready):
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen(1)
        listener.settimeout(12)
        with ready.open("x", encoding="ascii") as output:
            print(listener.getsockname()[1], file=output)
        conn, _ = listener.accept()
        with conn, conn.makefile("rb") as stream:
            conn.settimeout(85)
            answered = set()
            for _ in range(4096):
                header = stream.read(4)
                if len(header) != 4:
                    return
                size = int.from_bytes(header, "big")
                if not 14 <= size <= MAX_FRAME:
                    return
                frame = stream.read(size)
                if len(frame) != size:
                    return
                response = answer(frame)
                if response is not None:
                    conn.sendall(len(response).to_bytes(4, "big") + response)
                    if response[12:14] == b"\x08\x00":
                        transaction = response[36:38] + response[42:44]
                        if transaction not in answered:
                            answered.add(transaction)
                            print("FD_FIXTURE_DNS_ANSWER", flush=True)
                            detail = describe_reply(response[42:])
                            if detail is not None:
                                print(detail, flush=True)

if __name__ == "__main__":
    serve(Path(sys.argv[1]))
