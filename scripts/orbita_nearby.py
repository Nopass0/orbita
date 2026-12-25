#!/usr/bin/env python3
"""Private two-VM link for Orbita's named VirtIO ports.

Use a new private directory on the same host as QEMU. This transports
framed guest bytes, not paths, host files, commands or clipboard contents.
The two simulated transports share the same endpoints; the USB cable can
be unplugged without affecting a Bluetooth transfer.
"""
import argparse
import asyncio
import contextlib
import fcntl
import json
import os
from pathlib import Path
import signal
import socket
import stat
import struct

PORT = "org.orbita.nearby.v1"
SLOTS = ("a", "b")
HEADER = struct.Struct("<4sBBHII")
PRESENCE = struct.Struct("<BBBI")
MAGIC = b"ONR1"
STATUS, QUERY, HELLO, OFFER, ACCEPT, DATA, ACK, SAVED, REJECT, CANCEL, ERROR, BYE = range(12)
USB, BLUETOOTH = 1, 2
MAX_FRAME = 4096
MAX_BUFFER = 128 * 1024


def _address(root, name):
    address = os.fspath(Path(root).absolute() / (name + ".sock"))
    if len(os.fsencode(address)) >= 100:
        raise ValueError("Use a shorter directory for local sockets")
    return address


def devices(root, slot, *, arm=False, bus=None, reconnect=False):
    """QEMU arguments for a new bus, or port 4 on a bus with max_ports=5."""
    if slot not in SLOTS:
        raise ValueError("Expected a or b")
    path = _address(root, slot).replace(",", ",,")
    result = []
    if bus is None:
        bus = "handset"
        transport = "device" if arm else "pci"
        result.extend(["-device", f"virtio-serial-{transport},id={bus},max_ports=5"])
    backend = f"socket,id=nearby,path={path}"
    if reconnect:
        backend += ",reconnect=1"
    result.extend(["-chardev", backend, "-device",
                   f"virtserialport,bus={bus}.0,nr=4,name={PORT},chardev=nearby"])
    return result


def _private(path):
    info = os.lstat(path)
    if (not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid()
            or stat.S_IMODE(info.st_mode) != 0o700):
        raise ValueError("The socket directory must be owned by this user with mode 0700")


def _next(generation):
    return (generation + 1) & 0xffff_ffff or 1


class Broker:
    """Two fixed slots. No external listener and no forwarding between sessions."""

    def __init__(self, root, usb=True):
        self.root = Path(root)
        self.cable = usb
        self.generation = self.usb_generation = 1
        self.peers = {}
        self.blocked = set()
        self.counts = {key: dict(connections=0, frames=0, discarded=0,
                                 usb_bytes=0, bluetooth_bytes=0, offers=0, saved=0)
                       for key in SLOTS}
        self.servers = []
        self.handles = []
        self.directory = None
        self.closing = False

    async def __aenter__(self):
        self.root.mkdir(mode=0o700, exist_ok=True)
        _private(self.root)
        descriptor = os.open(self.root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BaseException:
            os.close(descriptor)
            raise
        self.directory = descriptor
        try:
            for name in (*SLOTS, "control"):
                path = _address(self.root, name)
                if os.path.lexists(path):
                    raise FileExistsError(path)
                server = await asyncio.start_unix_server(
                    lambda r, w, name=name: self.handle(name, r, w), path=path,
                    limit=8192 if name != "control" else 128,
                )
                self.servers.append(server)
                self.handles.append((path, os.lstat(path).st_ino))
                os.chmod(path, 0o600)
        except BaseException:
            await self.close()
            raise
        return self

    async def __aexit__(self, *_):
        await self.close()

    async def close(self):
        self.closing = True
        for server in self.servers:
            server.close()
        for writer in self.peers.values():
            writer.transport.abort()
        self.peers.clear()
        for server in self.servers:
            await server.wait_closed()
        for path, inode in self.handles:
            with contextlib.suppress(FileNotFoundError):
                current = os.lstat(path)
                if current.st_ino == inode and stat.S_ISSOCK(current.st_mode):
                    os.unlink(path)
        if self.directory is not None:
            os.close(self.directory)
            self.directory = None

    def status(self):
        return {"a": "a" in self.peers, "b": "b" in self.peers, "usb": self.cable}

    async def request(self, request):
        """Subclasses may route selected commands to per-guest devices."""
        return self.command(request)

    def command(self, request):
        if request == "stats":
            return {slot: dict(values) for slot, values in self.counts.items()}
        if request in ("usb on", "usb off"):
            cable = request == "usb on"
            if cable != self.cable:
                self.cable = cable
                self._notify()
        elif request in ("connect a", "connect b"):
            self.blocked.discard(request[-1])
        elif request in ("disconnect a", "disconnect b"):
            slot = request[-1]
            self.blocked.add(slot)
            writer = self.peers.pop(slot, None)
            if writer:
                writer.transport.abort()
                self._notify(changed=True)
        elif request != "status":
            return {"error": "unknown command"}
        return self.status()

    def _send_status(self, slot):
        if slot not in self.peers:
            return
        writer = self.peers[slot]
        if writer.transport.get_write_buffer_size() >= MAX_BUFFER:
            writer.transport.abort()
            return
        state = PRESENCE.pack(SLOTS.index(slot), self.cable, len(self.peers) == 2,
                              self.usb_generation)
        writer.write(HEADER.pack(MAGIC, STATUS, 0, len(state), self.generation, 0) + state)

    def _notify(self, changed=False):
        if changed:
            self.generation = _next(self.generation)
        self.usb_generation = _next(self.usb_generation)
        for slot in self.peers:
            self._send_status(slot)

    async def handle(self, slot, reader, writer):
        try:
            if self.closing:
                return
            if slot == "control":
                request = await asyncio.wait_for(reader.readline(), timeout=3)
                result = await self.request(request.decode("ascii").strip())
                writer.write((json.dumps(result) + "\n").encode("ascii"))
                await writer.drain()
                return
            if slot in self.peers or slot in self.blocked:
                return
            self.peers[slot] = writer
            counts = self.counts[slot]
            counts["connections"] += 1
            writer.transport.set_write_buffer_limits(high=64 * 1024, low=16 * 1024)
            self._notify(changed=True)
            other = "a" if slot == "b" else "b"
            while self.peers.get(slot) is writer:
                header = await reader.readexactly(HEADER.size)
                magic, kind, mode, length, epoch, xid = HEADER.unpack(header)
                if magic != MAGIC or length > MAX_FRAME - HEADER.size:
                    return
                if kind == QUERY and not (mode or length or epoch or xid):
                    self._send_status(slot)
                    await writer.drain()
                    continue
                # Never allow a guest to mint a broker control message.
                if not HELLO <= kind <= BYE or mode not in (USB, BLUETOOTH):
                    return
                data = await reader.readexactly(length)
                if self.peers.get(slot) is not writer:
                    return
                target = self.peers.get(other)
                expected = self.usb_generation if mode == USB else self.generation
                if target is None or epoch != expected or (mode == USB and not self.cable):
                    counts["discarded"] += 1
                    continue
                target.write(header + data)
                try:
                    await target.drain()
                    counts["frames"] += 1
                    if kind == DATA and length > 4:
                        key = "usb_bytes" if mode == USB else "bluetooth_bytes"
                        counts[key] += length - 4  # exclude the file offset
                    elif kind == OFFER:
                        counts["offers"] += 1
                    elif kind == SAVED:
                        self.counts[other]["saved"] += 1
                except (ConnectionError, OSError):
                    # Do not tear down the healthy side along with the peer.
                    if self.peers.get(other) is target:
                        del self.peers[other]
                        target.transport.abort()
                        self._notify(changed=True)
        except (asyncio.IncompleteReadError, asyncio.TimeoutError, ValueError, OSError):
            pass
        finally:
            if self.peers.get(slot) is writer:
                del self.peers[slot]
                self._notify(changed=True)
            writer.close()
            with contextlib.suppress(ConnectionError, OSError):
                await writer.wait_closed()


def control(root, command, timeout=3):
    """Issue one local management command. This has no access to file contents."""
    _private(root)
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        if not command.isascii() or len(command) > 120 or not command.isprintable():
            raise ValueError("Invalid local management command")
        client.settimeout(timeout)
        client.connect(_address(root, "control"))
        client.sendall((command + "\n").encode("ascii"))
        with client.makefile("rb") as source:
            return json.loads(source.readline(16 * 1024))


async def serve(args):
    stopped = asyncio.Event()
    loop = asyncio.get_running_loop()
    for sig in (signal.SIGINT, signal.SIGTERM):
        loop.add_signal_handler(sig, stopped.set)
    async with Broker(args.root, args.usb == "on") as broker:
        print(json.dumps(broker.status()), flush=True)
        await stopped.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    for name in ("serve", "status", "stats", "usb", "connect", "disconnect"):
        sub = actions.add_parser(name)
        sub.add_argument("root", type=Path)
        if name == "serve":
            sub.add_argument("--usb", choices=("on", "off"), default="on")
        if name == "usb":
            sub.add_argument("value", choices=("on", "off"))
        if name in ("connect", "disconnect"):
            sub.add_argument("value", choices=SLOTS)
    args = parser.parse_args()
    if args.action == "serve":
        asyncio.run(serve(args))
    else:
        print(json.dumps(control(args.root, (args.action + " " + getattr(args, "value", "")).strip())))


if __name__ == "__main__":
    main()
