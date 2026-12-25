"""Bounded input, camera stream and launcher contract, no QEMU or Pillow."""
import io
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import unittest

try:
    import orbita_camera as cam
except ModuleNotFoundError:
    from scripts import orbita_camera as cam


HERE = Path(__file__).resolve().parent
DEMO = HERE.parent / "crates/orbita-ui/src/apps/video/spiral.avi"


def chunk(tag, data):
    return struct.pack("<4sI", tag, len(data)) + data + bytes(len(data) & 1)


class CameraTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.frames = cam.load(DEMO)
        cls.first = bytes(cls.frames[0])
        cls.second = bytes(cls.frames[1])

    def test_raw_avi_jpeg_and_exif_thumbnail_boundaries(self):
        self.assertEqual(len(self.frames), 48)
        self.assertEqual(cam.frames(self.first), (self.first,))
        self.assertEqual(cam.frames(b"".join(self.frames)), self.frames)
        embedded = (b"\xff\xd8\xff\xe1" + struct.pack(">H", len(self.second) + 2)
                    + self.second + self.first[2:])
        self.assertEqual(cam.frames(embedded + self.first), (embedded, self.first))

    def test_riff_sizes_record_alignment_and_zero_length_hold(self):
        def avi(content):
            return chunk(b"RIFF", b"AVI " + chunk(b"LIST", b"movi" + content))

        other = chunk(b"JUNK", b"x")
        real = chunk(b"00dc", self.first)
        hold = chunk(b"00dc", b"")
        record = chunk(b"LIST", b"rec " + other + real + hold)
        images = cam.frames(avi(record))
        self.assertIs(images[0], images[1])
        self.assertEqual(images, (self.first, self.first))
        for bad in [avi(hold), avi(real)[:-1], avi(other), avi(real + b"00"),
                    avi(real + chunk(b"00dc", self.first + b"0")), avi(real + real[:-1]),
                    avi(chunk(b"LIST", b"rec " + record)), b"RIFF"]:
            with self.assertRaises(ValueError):
                cam.frames(bad)

    def test_limits_and_file_type_are_checked_before_streaming(self):
        huge = bytearray(self.first)
        start = huge.index(b"\xff\xc0")
        huge[start + 5:start + 9] = struct.pack(">HH", 1920, 1920)
        for bad in [b"", b"\xff\xd8\xff\xd9", self.first[:-1], self.first + b"\xff\xd8",
                    self.first * (cam.FRAME_COUNT + 1), bytes(huge),
                    self.first[:-2] + bytes(cam.FRAME_LIMIT) + b"\xff\xd9"]:
            with self.assertRaises(ValueError):
                cam.frames(bad)
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(ValueError):
                cam.load(tmp)
            path = Path(tmp) / "my clip, проба.mjpg"
            path.write_bytes(self.first + self.second)
            source = cam.load(path)
            self.assertEqual(path.read_bytes(), self.first + self.second)
            with path.open("wb") as output:
                output.truncate(cam.INPUT_LIMIT + 1)
            with self.assertRaises(ValueError):
                cam.load(path)
            self.assertEqual(source, (self.first, self.second))

    def test_short_reads_partial_writes_and_wrapping(self):
        class Port:
            def __init__(self, raw):
                self.incoming = io.BytesIO(raw)
                self.sent = io.BytesIO()

            def read(self, count):
                return self.incoming.read(min(count, 2))

            def write(self, data):
                return self.sent.write(data[:7])

        seq = (45, 0xFFFFFFFF, 1)
        source = Port(b"".join(struct.pack("<4sI", b"OCR1", i) for i in seq))
        cam.serve(source, self.frames[:2])
        expected = b"".join(struct.pack("<4sII", b"OCF1", i, len(b)) + b
                            for i, b in zip(seq, [self.first, self.second, self.first]))
        self.assertEqual(source.sent.getvalue(), expected)
        for value in [b"../a.jpg", b"OCR1\0\0\0\0", b"CAM1\x01\0\0\0"]:
            port = Port(value)
            with self.assertRaises(ValueError):
                cam.serve(port, self.frames)
            self.assertFalse(port.sent.getvalue())
        port = Port(b"OCR1")
        cam.serve(port, self.frames)
        self.assertFalse(port.sent.getvalue())

    @unittest.skipIf(os.name == "nt", "Unix domain socket contract")
    def test_camera_and_modem_share_exactly_one_bus(self):
        class Running:
            @staticmethod
            def poll():
                return None

        for modem in (True, False):
            with tempfile.TemporaryDirectory() as tmp:
                camera = cam.Camera(DEMO)
                try:
                    args = camera.arguments(Path(tmp), modem)
                    self.assertEqual(sum(a.startswith("virtio-serial-pci") for a in args),
                                     int(not modem))
                    self.assertIn(f"virtserialport,bus=handset.0,nr=3,name={cam.PORT},chardev=cam", args)
                    self.assertNotIn(str(DEMO), " ".join(args))
                    with socket.socket(socket.AF_UNIX) as client:
                        client.settimeout(3)
                        client.connect(str(Path(tmp) / "camera.sock"))
                        camera.start(Running())
                        client.sendall(struct.pack("<4sI", b"OCR1", 42))
                        with client.makefile("rb") as reader:
                            self.assertEqual(reader.read(12), struct.pack("<4sII", b"OCF1", 42,
                                                                         len(self.first)))
                            self.assertEqual(reader.read(len(self.first)), self.first)
                finally:
                    camera.close()
                self.assertFalse(camera.worker.is_alive())

    def test_cli_rejects_server_duplicates_and_empty_input(self):
        bad = (["server", "--camera"], ["phone", "--camera", "--camera"],
               ["phone", "--camera="])
        for args in bad:
            result = subprocess.run([sys.executable, HERE / "qemu-bundle.py", *args],
                                    capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 2)
            self.assertIn(b"--camera", result.stderr)


if __name__ == "__main__":
    unittest.main()
