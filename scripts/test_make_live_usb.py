import importlib.util
import io
import struct
import hashlib
import runpy
import tempfile
import zipfile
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
    def test_archive_contains_only_current_live_files(self):
        build = runpy.run_path(str(Path(__file__).with_name("build-live.py")))
        with tempfile.TemporaryDirectory(dir=build["ROOT"]) as work:
            folder = Path(work) / "Live"
            folder.mkdir()
            (folder / "unrelated").write_bytes(b"user")
            source = Path(work) / "sample.efi"
            source.write_bytes(sample_efi())
            build["publish"](source, folder)
            with zipfile.ZipFile(Path(work) / "Orbita-Live-USB.zip") as bundle:
                self.assertEqual(set(bundle.namelist()), {"BOOTX64.EFI", "BOOTX64.sha256",
                    "Orbita-USB.ps1", "live-usb.md", "SHA256SUMS", "Orbita-Live-x86_64.img"})
                self.assertEqual(bundle.read("BOOTX64.EFI"), source.read_bytes())
                self.assertEqual(bundle.read("BOOTX64.sha256").decode(), hashlib.sha256(sample_efi()).hexdigest())
                with bundle.open("Orbita-Live-x86_64.img") as image:
                    self.assertEqual(hashlib.file_digest(image, "sha256").hexdigest(),
                                     bundle.read("SHA256SUMS").decode().split()[0])
            self.assertEqual((folder / "unrelated").read_bytes(), b"user")

    def test_large_embedded_packages_still_fit_the_esp(self):
        source = sample_efi() + bytes(17 * 1024 * 1024)
        live.verify_loader(source)
        self.assertLess(live.MAX_LOADER + 4 * live.S, live.CLUSTERS * live.S)
        with self.assertRaises(ValueError):
            live.verify_loader(source + bytes(live.MAX_LOADER - len(source) + 1))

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
        entry = b[base+96:base+128]
        self.assertEqual(entry[:11], b"ORBITA  DAT")
        first = (struct.unpack_from("<H", entry, 20)[0] << 16) | struct.unpack_from("<H", entry, 26)[0]
        offset = base + (first-2)*512
        size = struct.unpack_from("<I",entry,28)[0]
        self.assertEqual(size, live.PROFILE_BYTES)
        self.assertEqual(b[offset:offset+16], b"ORBITA-PERSIST-1")
        self.assertEqual(struct.unpack_from("<II",b,offset+32), (size, size ^ 0xffffffff))
        self.assertEqual(struct.unpack_from("<I",b,f1+(first+size//512-1)*4)[0],live.EOC)
        self.assertLessEqual(offset+size,(live.ESP_START+live.ESP_SECTORS)*512)


if __name__ == "__main__":
    unittest.main()
