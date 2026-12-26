"""One queued interrupt report per firmware IN request, with no host USB.

OVMF's synchronous interrupt transfer stops the endpoint on timeout. Sending
from a second thread after a START acknowledgement can race STOP, at which
point usbredir discards the packet. Model a receiver that retains the user's
next change until the next IN subscription. Do not resend a delivered delta.
"""
from queue import Empty, Queue
from threading import Event
import time

from usb_hid_receiver import Receiver, START_INTERRUPT


class PollingReceiver(Receiver):
    def __init__(self, log=None):
        super().__init__()
        self.log = log
        self.pending = Queue(maxsize=1)

    def enqueue(self, dx=0, dy=0, left=False, vendor=False):
        sent = Event()
        self.pending.put_nowait((sent, (dx, dy, left, vendor)))
        return sent

    def report(self, dx=0, dy=0, left=False, vendor=False):
        for _ in range(10):
            offset = self.log.stat().st_size if self.log else 0
            if not self.enqueue(dx, dy, left, vendor).wait(5):
                raise RuntimeError("UEFI stopped polling the receiver") from self.failure
            if not self.dropped(offset):
                return
            print("usbredir discarded data outside the IN window, requeueing", flush=True)
        raise RuntimeError("usbredir missed ten consecutive IN windows")

    def dropped(self, offset):
        # A heavily loaded host can deschedule Python across the complete
        # 3 ms IN window. Only replay if QEMU explicitly rejected this
        # packet. An unknown message or guest-side timeout is never a retry.
        if self.log is None:
            return False
        until = time.monotonic() + .25
        with self.log.open("rb") as stream:
            while time.monotonic() < until:
                stream.seek(offset)
                out = stream.read(32768)
                if b"interrupt-token-in ep 82 summary" in out:
                    return False
                if b"received int packet while not started ep 82" in out:
                    return True
                time.sleep(.01)
        return False

    def handle(self, kind, tag, data):
        super().handle(kind, tag, data)
        if kind == START_INTERRUPT and data[0] == 0x82:
            try:
                sent, args = self.pending.get_nowait()
            except Empty:
                return
            super().report(*args)
            sent.set()
