import json
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory
import unittest

import desktop_usb as disk
import desktop_usb_reads as proof
from test_make_live_usb import sample_efi


def row(lba, count):
    return f"scsi_disk_dma_command_READ Read (sector {lba}, count {count})\n".encode("ascii")


class ReadProof(unittest.TestCase):
    def summary(self, data, window=None, reads=512):
        layout = dict(first_data_lba=4000, sectors_per_cluster=8, a=[10, 41], b=[42, 73])
        return proof.summarize(data, window, layout, ("a", "b"), disk.LARGE_SECTORS, reads)

    def test_missing_trace_does_not_interrupt_the_browser_gestures(self):
        with TemporaryDirectory() as folder:
            trace = proof.Trace(Path(folder))
            trace.first_window()
            trace.finish()
            with self.assertRaisesRegex(ValueError, "missing USB read trace"):
                trace.result({}, disk.SECTORS, 512)

    def test_first_receipt_separates_dialog_from_later_reads(self):
        first = row(2080, 1)+row(4064, 256)+row(4320, 8)+row(4319, 2)
        later = row(4336, 128)
        summary = self.summary(first+later, len(first), 395*512)
        self.assertTrue(summary["window_observed"])
        self.assertTrue(summary["matches_device_bytes"])
        self.assertEqual(summary["files"], [
            dict(lba=4064, sectors=256, commands=1, requested=256),
            dict(lba=4320, sectors=256, commands=1, requested=8)])
        self.assertEqual(summary["other"], dict(commands=2, requested=3))
        self.assertEqual(summary["tail"], [[0,0,1], [1,0,256], [2,0,8], [0,0,2]])
        self.assertEqual(self.summary(first+later, 0)["tail"], [])
        self.assertEqual(self.summary(first+later)["tail"][-1], [2,16,128])

    def test_repeated_reads_at_the_same_offset_are_counted(self):
        data = row(4000, 1)+row(4065, 16)*29
        result = self.summary(data)
        self.assertFalse(result["matches_device_bytes"])
        self.assertFalse(result["window_observed"])
        self.assertEqual(result["tail"], [[1,1,16]]*12)
        self.assertEqual(result["all_requested_bytes"], 465*512)
        self.assertEqual(result["files"][0]["requested"], 464)
        self.assertEqual(result["files"][1]["commands"], 0)
        self.assertNotIn("sector ", json.dumps(result))

    def test_truncated_stale_out_of_bounds_and_unexpected_events_are_rejected(self):
        data = row(4200, 1)
        for bad in (b"", data[:-1], data+b"private\n", b" "+data, data+row(0,1),
                    row(2047, 2), row(2080, 0), row(2080, 257), row(985087, 2),
                    row(985088, 1), data.replace(b"4200", b"04200"),
                    data.replace(b"READ", b"WRITE"), data*(proof.MAX_COMMANDS+1)):
            with self.assertRaises(ValueError):
                self.summary(bad)
        for bad in (-1, True, len(data)-1, len(data)+1):
            with self.assertRaises(ValueError):
                self.summary(data, bad)
        for bad in (-512, 1, True):
            with self.assertRaises(ValueError):
                self.summary(data, reads=bad)
        self.assertTrue(self.summary(row(985087, 1))["matches_device_bytes"])

    @unittest.skipUnless(all(shutil.which(c) for c in ("mkfs.fat", "mcopy", "mmd", "mshowfat")),
                         "FAT utilities required")
    def test_large_usb_uses_actual_chains_after_capture_and_excludes_earlier_and_later_reads(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            loader = root / "boot.efi"
            loader.write_bytes(sample_efi()+b"usb: protected BOT capacity="+bytes(6000))
            names = ("/EFI/BOOT/BOOTX64.EFI", "/system/desktop.tar", "/programs/example",
                     "/programs/example.files/icon.pak", "/programs/example.tools/helper.so")
            items = [(loader,name) for name in names[1:]]
            pins = {key:(loader.stat().st_size,"a"*64) for key in names}
            image = root / "packages.img"
            disk.create(image, loader, items, sectors=disk.LARGE_SECTORS)
            trace = root / "usb-reads.trace"
            trace.write_bytes(b"boot activity\n")
            monitor = proof.Trace(root)
            with trace.open("ab") as stream:
                stream.write(row(4088, 4))
                stream.flush()
                monitor.first_window()
                stream.write(row(4104, 4))
            monitor.finish()
            with trace.open("ab") as stream:
                stream.write(b"later activity\n")
            result = monitor.result(pins, disk.LARGE_SECTORS, 4096)
            self.assertEqual(result["tail"], [[3,0,4]])
            self.assertTrue(result["matches_device_bytes"])
            self.assertEqual(result["files"][2]["lba"], 4088)
            self.assertEqual(result["files"][3]["requested"], 0)
            with self.assertRaises(ValueError):
                monitor.result(pins, disk.SECTORS, 4096)
            trace.write_bytes(b"")
            with self.assertRaises(ValueError):
                monitor.result(pins, disk.LARGE_SECTORS, 4096)
