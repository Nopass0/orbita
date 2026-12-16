import importlib.util
import io
import struct
import unittest
import zlib
from pathlib import Path

spec = importlib.util.spec_from_file_location("live", Path(__file__).with_name("make-live-usb.py"))
live = importlib.util.module_from_spec(spec)
spec.loader.exec_module(live)


def sample_efi():
    """Minimal synthetic PE headers and fixture bytes, never executed."""
    pe = bytearray(1337)
    pe[:2] = b"MZ"
    struct.pack_into("<I", pe, 0x3c, 0x80)
    pe[0x80:0x84] = b"PE\0\0"
    struct.pack_into("<H", pe, 0x84, 0x8664)
    struct.pack_into("<H", pe, 0x98, 0x20b)
    struct.pack_into("<H", pe, 0x98 + 68, 10)
    pe[300:300 + len(live.LIVE_MARKER)] = live.LIVE_MARKER
    return pe


class LiveImageTests(unittest.TestCase):
    def test_standard_kernel_is_rejected(self):
        d = sample_efi()
        d[300] = 0
        with self.assertRaisesRegex(ValueError, "disk-isolated"):
            live.verify_loader(d)

    def test_gpt_crc_and_mirror(self):
        f = io.BytesIO()
        live.write_image(f, sample_efi())
        b = f.getbuffer()
        self.assertEqual(b[510:512], b"\x55\xaa")
        self.assertEqual(b[450], 0xEE)
        for lba, copy in ((1, 2), (live.DISK_SECTORS - 1, live.DISK_SECTORS - 33)):
            header = bytearray(b[lba*512:lba*512+92])
            self.assertEqual(header[:8], b"EFI PART")
            crc, = struct.unpack_from("<I", header, 16)
            header[16:20] = b"\0" * 4
            self.assertEqual(crc, zlib.crc32(header))
            table = b[copy*512:(copy+32)*512]
            self.assertEqual(struct.unpack_from("<I", header, 88)[0], zlib.crc32(table))
            self.assertEqual(table[:16], live.ESP_GUID.bytes_le)

    def test_loader_larger_than_original_limit_uses_contiguous_esp_space(self):
        source = sample_efi()
        source.extend(bytes(18 * 1024 * 1024 - len(source) - 1))
        source.append(0x42)
        f = io.BytesIO()
        live.write_image(f, source)
        with f.getbuffer() as image:
            base = (live.ESP_START + live.DATA) * live.S
            start = base + 4 * live.S
            self.assertTrue(image[start:start + len(source)] == source)
            fat = (live.ESP_START + live.RESERVED) * live.S
            clusters = (len(source) + live.S - 1) // live.S
            self.assertEqual(struct.unpack_from("<I", image, fat + 4 * (5 + clusters))[0], live.EOC)
            self.assertLess(start + len(source), (live.ESP_START + live.ESP_SECTORS) * live.S)

    def test_loader_above_budget_is_rejected(self):
        source = sample_efi()
        source.extend(bytes(live.MAX_EFI_BYTES + 1 - len(source)))
        with self.assertRaisesRegex(ValueError, r"exceeds the .* loader budget"):
            live.write_image(io.BytesIO(), source)

    def test_contiguous_fat_loader_matches_source(self):
        source = sample_efi()
        f = io.BytesIO()
        live.write_image(f, source)
        b = f.getbuffer()
        f1 = (live.ESP_START + live.RESERVED) * 512
        fs = live.FAT_SECTORS * 512
        self.assertEqual(b[f1:f1+fs], b[f1+fs:f1+2*fs])
        base = (live.ESP_START + live.DATA) * 512
        self.assertEqual(b[base+2*512+64:base+2*512+75], b"BOOTX64 EFI")
        self.assertEqual(list(struct.unpack_from("<III", b, f1+6*4)), [7, 8, live.EOC])
        self.assertEqual(b[base+4*512:base+4*512+len(source)], source)


if __name__ == "__main__":
    unittest.main()
