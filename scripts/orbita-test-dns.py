"""Loopback-only UDP fixture, not a DNS service: one name, fixed address, no forwarding."""
from pathlib import Path
import socket
from sys import argv

QUESTION = bytes.fromhex("06 6f7262697461 04 74657374 00 0001 0001")
QUERY = bytes.fromhex("0100 0001 0000 0000 0000") + QUESTION
ANSWER = bytes.fromhex("c00c 0001 0001 00000000 0004 0a000202")


def reply(packet):
    """Respect the query ID and only the exact A/IN question from this fixture."""
    if len(packet) != len(QUERY) + 2 or packet[2:] != QUERY:
        return None
    return packet[:2] + bytes.fromhex("8180 0001 0001 0000 0000") + QUESTION + ANSWER


def serve(port, ready):
    """Reply once on localhost, then exit; all other input gets no response."""
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as server:
        server.bind(("127.0.0.1", port))
        server.settimeout(75)
        Path(ready).touch(exist_ok=False)
        for _ in range(32):
            request, sender = server.recvfrom(512)
            answer = reply(request)
            if answer is not None:
                server.sendto(answer, sender)
                return
        raise RuntimeError("no test query within the datagram budget")


if __name__ == "__main__":
    serve(int(argv[1]), argv[2])
