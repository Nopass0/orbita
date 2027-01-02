"""Check the shutter reader fixture and its two dialog outcomes offline."""
from pathlib import Path
import runpy
from struct import unpack_from
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

HERE = Path(__file__).parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    shutter = runpy.run_path(str(HERE / "qemu-win-shutter.py"))


def record(empty=False):
    count = 7 if empty else 6
    boot = ("Orbita OS: orbitafs medium=disk\n"
            f"native: Windows dialog parked pid=5 calls={count} saved_bytes=8192\n")
    done = (f"native: Windows dialog resumed pid=5 calls={count}\n"
            f"native: Windows ring3 pid=5 calls={count + 2} exit={int(empty)} "
            "load_ms=1 run_ms=2 peak_threads=1 unknown=0\n")
    return boot, done


class ShutterTests(unittest.TestCase):
    def test_only_pinned_source_before_compilation(self):
        with TemporaryDirectory() as temp, patch("subprocess.run") as execute:
            work = Path(temp)
            source = work / "unrecognized.c"
            link = work / "alias.c"
            link.symlink_to(source)
            source.write_bytes(bytes(4496))
            for path in [link, source, work, work / "missing"]:
                with self.subTest(path=path), self.assertRaises(ValueError):
                    shutter["build"](work, path, "cc", "linker")
            source.write_bytes(b"short")
            with self.assertRaises(ValueError):
                shutter["build"](work, source, "cc", "linker")
            execute.assert_not_called()

    def test_synthetic_makernote_is_addressed_from_both_directories(self):
        for expected in (0, 1, 1_234_567, 9_999_999):
            image = shutter["jpeg"](expected)
            self.assertEqual(image[:4], b"\xff\xd8\xff\xe1")
            end = 4 + unpack_from(">H", image, 4)[0]
            self.assertEqual(image[6:12], b"Exif\0\0")
            self.assertEqual(image[:2] + image[end:], shutter["jpeg"](None))

            def fields(tiff, offset):
                count, = unpack_from("<H", tiff, offset)
                return dict((tag, (kind, size, value)) for tag, kind, size, value in
                            (unpack_from("<HHII", tiff, offset + 2 + 12*i)
                             for i in range(count)))

            outer = image[12:end]
            directory = fields(outer, unpack_from("<I", outer, 4)[0])
            self.assertEqual(set(directory), {0x10F, 0x110, 0x8769})
            self.assertTrue(outer[directory[0x10F][2]:].startswith(b"NIKON\0"))
            exif = fields(outer, directory[0x8769][2])
            self.assertEqual(set(exif), {0x927C})
            kind, length, pos = exif[0x927C]
            self.assertEqual(kind, 7)
            note = outer[pos:pos + length]
            self.assertEqual(note[:10], b"Nikon\0\x02\0\0\0")
            inner = note[10:]
            tags = fields(inner, unpack_from("<I", inner, 4)[0])
            self.assertEqual(tags, {0xA7: (4, 1, expected)})
            self.assertEqual(image.index(b"\xa7\0\x04\0") % 4, 0)

    def test_dialog_results_cannot_be_interchanged_or_truncated(self):
        for empty, text in [(True, "could not determine value!"), (False, "shutter count: 1,234,567")]:
            body = text
            text = "dsc 0123.jpg " + body
            shutter["check_message"](text, empty=empty)
            for wrong in ("", body, text[:-1], text + "8", text.replace("0123", "0124"),
                          "dsc 0123.jpg shutter count: 1234567"):
                with self.subTest(text=wrong), self.assertRaises(RuntimeError):
                    shutter["check_message"](wrong, empty=empty)
            with self.assertRaises(RuntimeError):
                shutter["check_message"](text, empty=not empty)

    def test_windows_process_reads_then_reports_result(self):
        check = shutter["check_process"]
        for empty in (True, False):
            boot, done = record(empty)
            check(boot, empty=empty, pending=True)
            check(boot + done, empty=empty, pending=False)
            with self.assertRaises(RuntimeError):
                check(boot, empty=not empty, pending=True)
            for log in (boot, boot + done * 2, boot + done.replace("unknown=0", "unknown=1"),
                        boot + done.replace("pid=5", "pid=6", 1),
                        boot + done.replace(f"exit={int(empty)}", f"exit={int(not empty)}"),
                        boot + done + "desktop: builtin terminal opened\n",
                        boot + done + "shell-clock: start\n",
                        boot + done + "native: Linux ring3 pid=7\n",
                        boot + done + "compat offloaded to AP worker"):
                with self.subTest(log=log), self.assertRaises(RuntimeError):
                    check(log, empty=empty, pending=False)


if __name__ == "__main__":
    unittest.main()
