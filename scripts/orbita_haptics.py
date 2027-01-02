"""A deterministic virtual actuator. Never drives the host's physical hardware."""
from collections import deque
import struct
import time

try:
    from orbita_port import Channel
except ModuleNotFoundError:
    from scripts.orbita_port import Channel


PORT = "org.orbita.haptics.v1"
REQUEST = struct.Struct("<4sIHBB")
REPLY = struct.Struct("<4sIBB2x")


class Haptics(Channel):
    """One emulated actuator. Mode and presence can change while the guest runs."""

    def __init__(self, *, variable=True, present=True, number=1):
        if number not in (1, 2, 3, 4):
            raise ValueError("choose a free non-console port 1..4")
        super().__init__("haptics", "haptics", number, PORT)
        self.variable = variable
        self.present = present
        self.queries = 0
        self.cancels = 0
        self._last = 0
        self._history = deque(maxlen=128)
        self._deadline = 0.0

    @property
    def active(self):
        return self.present and time.monotonic() < self._deadline

    @property
    def pulses(self):
        """Newest 128 accepted requests as (duration ms, amplitude or None)."""
        return list(self._history)

    def reply(self, request):
        if len(request) != REQUEST.size:
            raise ValueError("short haptic request")
        magic, seq, ms, amplitude, action = REQUEST.unpack(request)
        if magic != b"OHV1" or not seq or seq == self._last:
            raise ValueError("invalid or repeated haptic request")
        if action == 1:
            if not 1 <= ms <= 250:
                raise ValueError("invalid one-shot duration")
        elif action not in (0, 2) or ms or amplitude:
            raise ValueError("invalid haptic command")
        self._last = seq
        capabilities = (2 if self.variable else 1) if self.present else 0
        accepted = True
        if action == 0:
            self.queries += 1
        elif action == 1:
            accepted = self.present and (self.variable or not amplitude)
            if accepted:
                self._history.append((ms, amplitude or None))
                self._deadline = time.monotonic() + ms / 1000
        else:
            self.cancels += 1
            self._deadline = 0
        if not self.present:
            self._deadline = 0
        return REPLY.pack(b"OHR1", seq, int(accepted), capabilities)

    def serve(self, port):
        try:
            while True:
                request = bytearray()
                while len(request) < REQUEST.size:
                    part = port.read(REQUEST.size - len(request))
                    if not part:
                        if request:
                            raise ValueError("truncated haptic command")
                        return
                    request.extend(part)
                pending = memoryview(self.reply(request))
                while pending:
                    n = port.write(pending)
                    if not n:
                        raise BrokenPipeError("haptic channel closed")
                    pending = pending[n:]
                port.flush()
        finally:
            self._deadline = 0
