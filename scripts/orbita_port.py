"""Private host endpoint shared by a VM's request/reply device channels."""
from contextlib import ExitStack
import os
import secrets
import socket
import threading
import time


class Channel:
    """A single-client Unix socket or a QEMU duplex pipe on Windows."""

    def __init__(self, label, backend, number, service):
        self.label = label
        self.backend = backend
        self.number = number
        self.service = service
        self.worker = None
        self.error = None
        self.handles = ExitStack()
        self.listener = None

    def arguments(self, work, bus):
        if os.name == "nt":
            self.name = f"orbita-{self.label}-" + secrets.token_hex(16)
            backend = f"pipe,id={self.backend},path={self.name}"
        else:
            self.listener = self.handles.enter_context(socket.socket(socket.AF_UNIX))
            self.listener.bind(str(work / f"{self.label}.sock"))
            self.listener.listen(1)
            self.listener.settimeout(0.15)
            backend = f"socket,id={self.backend},path={self.label}.sock,server=off"
        return ([] if bus else ["-device", "virtio-serial-pci,id=handset,max_ports=4"]) + [
            "-chardev", backend,
            "-device", f"virtserialport,bus=handset.0,nr={self.number},name={self.service},chardev={self.backend}",
        ]

    def connect(self, process):
        end = time.monotonic() + 15
        while process.poll() is None and time.monotonic() < end:
            if self.listener is not None:
                try:
                    conn = self.handles.enter_context(self.listener.accept()[0])
                except socket.timeout:
                    continue
                self.listener.close()
                conn.settimeout(None)
                return self.handles.enter_context(conn.makefile("rwb", buffering=0))
            try:
                return self.handles.enter_context(open("\\\\.\\pipe\\" + self.name, "r+b", buffering=0))
            except OSError as exc:
                if getattr(exc, "winerror", None) not in (2, 231):
                    raise
                time.sleep(0.04)
        raise TimeoutError(f"QEMU {self.label} connection failed")

    def serve(self, port):
        raise NotImplementedError

    def start(self, process):
        port = self.connect(process)

        def worker():
            try:
                self.serve(port)
            except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
                pass
            except (OSError, ValueError) as exc:
                if process.poll() is None:
                    self.error = exc

        self.worker = threading.Thread(target=worker, daemon=True, name=f"Orbita virtual {self.label}")
        self.worker.start()

    def close(self):
        if self.worker is not None:
            self.worker.join(timeout=3)
        self.handles.close()
        if self.error is not None:
            raise self.error
