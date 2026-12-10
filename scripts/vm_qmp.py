"""Bounded POSIX transport for the isolated VM's private QMP pipes."""

import json
import os
import select
import time


class VmQmp:
    """Use a single deadline across a QMP operation, including unsolicited events."""

    MAX_LINE = 64 * 1024

    def __init__(self, reader, writer, timeout=5):
        if timeout <= 0:
            raise ValueError("QMP timeout must be positive")
        self.reader = reader.fileno()
        self.writer = writer.fileno()
        self.timeout = timeout
        self.sequence = 0
        self.pending = bytearray()
        os.set_blocking(self.reader, False)
        os.set_blocking(self.writer, False)
        greeting = self._read(time.monotonic() + self.timeout)
        if not isinstance(greeting.get("QMP"), dict):
            raise RuntimeError("VM did not send a QMP greeting")
        self.call("qmp_capabilities")

    @staticmethod
    def _wait(readable, writable, deadline):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("VM QMP operation exceeded its deadline")
        read, write, _ = select.select(readable, writable, [], remaining)
        if not read and not write:
            raise TimeoutError("VM QMP operation exceeded its deadline")

    def _read(self, deadline):
        while time.monotonic() < deadline:
            end = self.pending.find(b"\n")
            if end != -1:
                line = bytes(self.pending[:end])
                del self.pending[:end + 1]
                response = json.loads(line)
                if not isinstance(response, dict):
                    raise ValueError("VM QMP reply is not an object")
                return response
            if len(self.pending) >= self.MAX_LINE:
                raise ValueError("VM QMP reply exceeds byte limit")
            self._wait([self.reader], [], deadline)
            try:
                chunk = os.read(self.reader, min(4096, self.MAX_LINE - len(self.pending)))
            except BlockingIOError:
                continue
            if not chunk:
                raise RuntimeError("VM closed QMP pipe")
            self.pending.extend(chunk)
        raise TimeoutError("VM QMP operation exceeded its deadline")

    def call(self, name, **args):
        """Send one local command; return its matching response or raise on failure."""
        deadline = time.monotonic() + self.timeout
        self.sequence += 1
        packet = json.dumps({"execute": name, "arguments": args, "id": self.sequence}).encode() + b"\n"
        if len(packet) > self.MAX_LINE:
            raise ValueError("VM QMP request exceeds byte limit")
        offset = 0
        while offset < len(packet):
            self._wait([], [self.writer], deadline)
            try:
                offset += os.write(self.writer, packet[offset:])
            except BlockingIOError:
                continue
        while True:
            reply = self._read(deadline)
            if type(reply.get("id")) is int and reply["id"] == self.sequence:
                if "event" in reply or ("error" in reply) == ("return" in reply):
                    raise ValueError("invalid matching VM QMP reply envelope")
                if "error" in reply:
                    error = reply["error"]
                    if not isinstance(error, dict) or not all(
                        isinstance(error.get(key), str) for key in ("class", "desc")
                    ):
                        raise ValueError("invalid VM QMP error envelope")
                    raise RuntimeError(f"{name}: {error['class']}: {error['desc']}")
                return reply["return"]
