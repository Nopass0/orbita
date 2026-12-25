"""Two private AF_UNIX endpoints and their independent cable controller."""
import asyncio
import os
from pathlib import Path
import stat
import tempfile
import unittest

if os.name != "posix":
    raise unittest.SkipTest("VM pairs require local Unix sockets")
if __package__:
    from . import orbita_nearby as link
else:
    import orbita_nearby as link


def frame(kind, mode, epoch, xid, body=b""):
    return link.HEADER.pack(link.MAGIC, kind, mode, len(body), epoch, xid) + body


async def read(reader):
    header = await asyncio.wait_for(reader.readexactly(16), 3)
    magic, kind, mode, size, generation, xid = link.HEADER.unpack(header)
    if magic != link.MAGIC:
        raise AssertionError("corrupted framing")
    body = await asyncio.wait_for(reader.readexactly(size), 3)
    return kind, mode, generation, xid, body


class Pair(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        root = tempfile.TemporaryDirectory(prefix="orbita-pair-")
        self.addCleanup(root.cleanup)
        self.root = Path(root.name)
        self.bus = await link.Broker(self.root).__aenter__()

    async def asyncTearDown(self):
        await self.bus.close()
        self.assertEqual(list(self.root.iterdir()), [])

    async def client(self, slot):
        r, w = await asyncio.open_unix_connection(str(self.root / (slot + ".sock")))
        self.addAsyncCleanup(self.close_client, w)
        return r, w

    async def close_client(self, writer):
        writer.close()
        await writer.wait_closed()

    async def pair(self):
        (ar, aw) = await self.client("a")
        initial = await read(ar)
        self.assertEqual(link.PRESENCE.unpack(initial[4])[:3], (0, 1, 0))
        (br, bw) = await self.client("b")
        first, second = await read(ar), await read(br)
        self.assertEqual(first[:4], second[:4])
        self.assertEqual(first[:2], (link.STATUS, 0))
        self.assertNotEqual(first[2], initial[2])
        a, b = link.PRESENCE.unpack(first[4]), link.PRESENCE.unpack(second[4])
        self.assertEqual(a[:3], (0, 1, 1))
        self.assertEqual(b[:3], (1, 1, 1))
        self.assertEqual(a[3], b[3])
        return ar, aw, br, bw, first[2], a[3]

    async def command(self, command):
        return await asyncio.to_thread(link.control, self.root, command)

    async def test_transaction_remains_byte_exact_with_fragmented_and_coalesced_frames(self):
        ar, aw, br, bw, wireless, cable = await self.pair()
        data = bytes(range(256)) * 15 + b"\x00ONR1\xff"
        one = frame(link.DATA, link.USB, cable, 3, data)
        two = frame(link.CANCEL, link.USB, cable, 3)
        aw.write(one[:8])
        await aw.drain()
        aw.write(one[8:] + two)
        self.assertEqual(await read(br), (link.DATA, link.USB, cable, 3, data))
        self.assertEqual(await read(br), (link.CANCEL, link.USB, cable, 3, b""))
        bw.write(frame(link.HELLO, link.BLUETOOTH, wireless, 12, "Телефон".encode()))
        self.assertEqual((await read(ar))[4], "Телефон".encode())

    async def test_stats_are_directional_and_contain_no_paths_or_file_data(self):
        ar, aw, br, bw, _, cable = await self.pair()
        aw.write(frame(link.OFFER, link.USB, cable, 2, b"private.csv"))
        aw.write(frame(link.DATA, link.USB, cable, 2, b"\0\0\0\0secret"))
        await read(br)
        await read(br)
        bw.write(frame(link.SAVED, link.USB, cable, 2))
        await read(ar)
        stats = await self.command("stats")
        self.assertEqual(stats["a"]["usb_bytes"], 6)
        self.assertEqual(stats["a"]["saved"], 1)
        self.assertEqual(stats["b"]["usb_bytes"], 0)
        self.assertNotIn("private", str(stats))
        self.assertNotIn("secret", str(stats))

    async def test_management_changes_both_guests_and_keeps_bluetooth_independent(self):
        ar, aw, br, _, wireless, cable = await self.pair()
        initial = await self.command("status")
        self.assertEqual(initial, {"a": True, "b": True, "usb": True})
        self.assertIn("error", await self.command("usb invalid"))
        self.assertEqual(await self.command("status"), initial)
        self.assertFalse((await self.command("usb off"))["usb"])
        for reader in ar, br:
            state = await read(reader)
            self.assertEqual(state[2], wireless)
            self.assertEqual(link.PRESENCE.unpack(state[4])[1], 0)
        aw.write(frame(link.DATA, link.USB, cable, 2, b"discard"))
        aw.write(frame(link.DATA, link.BLUETOOTH, wireless, 2, b"kept"))
        self.assertEqual((await read(br))[4], b"kept")
        await self.command("usb on")
        current = link.PRESENCE.unpack((await read(ar))[4])[3]
        self.assertEqual(link.PRESENCE.unpack((await read(br))[4])[3], current)
        self.assertNotEqual(current, cable)
        aw.write(frame(link.DATA, link.USB, cable, 2, b"stale"))
        aw.write(frame(link.DATA, link.USB, current, 2, b"fresh"))
        self.assertEqual((await read(br))[4], b"fresh")

    async def test_detach_invalidates_partial_data_and_a_new_peer_gets_its_own_epoch(self):
        ar, aw, br, _, wireless, cable = await self.pair()
        aw.write(frame(link.DATA, link.USB, cable, 4, b"not replayed")[:18])
        await aw.drain()
        self.assertFalse((await self.command("disconnect b"))["b"])
        self.assertEqual(await asyncio.wait_for(br.read(1), 3), b"")
        detached = await read(ar)
        self.assertEqual(link.PRESENCE.unpack(detached[4])[2], 0)
        denied, _ = await self.client("b")
        self.assertEqual(await asyncio.wait_for(denied.read(1), 3), b"")
        await self.command("connect b")
        br, _ = await self.client("b")
        attached = await read(ar)
        self.assertNotEqual(attached[2], wireless)
        self.assertEqual((await read(br))[2], attached[2])
        aw.write(b"t replayed")
        aw.write(frame(link.HELLO, link.BLUETOOTH, attached[2], 3, b"new"))
        self.assertEqual((await read(br))[4], b"new")

    async def test_guest_cannot_send_a_host_presence_or_open_a_duplicate_slot(self):
        ar, aw, br, _, _, _ = await self.pair()
        duplicate, _ = await self.client("a")
        self.assertEqual(await asyncio.wait_for(duplicate.read(1), 3), b"")
        aw.write(frame(link.STATUS, 0, 1, 0, b"\0" * 7))
        self.assertEqual(await asyncio.wait_for(ar.read(1), 3), b"")
        self.assertEqual(link.PRESENCE.unpack((await read(br))[4])[2], 0)

    async def test_invalid_lengths_and_magic_close_the_sender(self):
        r, w = await self.client("a")
        await read(r)
        w.write(link.HEADER.pack(link.MAGIC, link.DATA, 1, link.MAX_FRAME, 1, 4))
        self.assertEqual(await asyncio.wait_for(r.read(1), 3), b"")
        r, w = await self.client("a")
        await read(r)
        w.write(frame(link.QUERY, 0, 0, 0))
        self.assertEqual((await read(r))[0], link.STATUS)
        w.write(b"?" * link.HEADER.size)
        self.assertEqual(await asyncio.wait_for(r.read(1), 3), b"")

    async def test_sockets_are_local_and_private_and_an_active_pair_cannot_be_replaced(self):
        self.assertEqual(stat.S_IMODE(os.lstat(self.root).st_mode), 0o700)
        for entry in self.root.iterdir():
            info = os.lstat(entry)
            self.assertEqual(stat.S_IMODE(info.st_mode), 0o600)
            self.assertTrue(stat.S_ISSOCK(info.st_mode))
        with self.assertRaises(BlockingIOError):
            await link.Broker(self.root).__aenter__()
        with tempfile.TemporaryDirectory() as other:
            os.chmod(other, 0o755)
            with self.assertRaises(ValueError):
                await link.Broker(other).__aenter__()
        self.assertEqual((await self.command("status"))["usb"], True)


class Arguments(unittest.TestCase):
    def test_arm_and_pci_guests_may_share_their_own_existing_controller(self):
        for arm in True, False:
            args = link.devices("/tmp/unit,one", "a", arm=arm)
            self.assertEqual(args[1], "virtio-serial-" + ("device" if arm else "pci")
                             + ",id=handset,max_ports=5")
            self.assertIn("nr=4,name=org.orbita.nearby.v1", args[-1])
            self.assertIn("unit,,one/a.sock", args[3])
            existing = link.devices("/tmp/two", "b", arm=arm, bus="board", reconnect=True)
            self.assertIn("bus=board.0", existing[-1])
            self.assertEqual(existing.count("-device"), 1)
            self.assertIn("b.sock,reconnect=1", existing[1])
        with self.assertRaises(ValueError):
            link.devices("/tmp", "../anything")


if __name__ == "__main__":
    unittest.main()
