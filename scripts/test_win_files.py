"""Exercise the original-program Files checks without starting an emulator."""
from hashlib import sha256
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

HERE = Path(__file__).parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    files = runpy.run_path(str(HERE / "qemu-win-files.py"))

BOOT = "Orbita OS: orbitafs medium=disk\n"
EVENT = "native: Windows ring3 pid=5 calls=31 exit=0 load_ms=28 run_ms=127 peak_threads=1 unknown=0\n"


class StockWindowsFiles(unittest.TestCase):
    def test_one_process_only_after_click(self):
        check = files["process"]
        check(BOOT)
        self.assertEqual(check(BOOT + EVENT, complete=True), (5, 31))
        with self.assertRaises(RuntimeError):
            check(BOOT + EVENT)
        for log in (BOOT, EVENT, BOOT + EVENT * 2, BOOT + EVENT.replace("exit=0", "exit=1"),
                    BOOT + EVENT.replace("unknown=0", "unknown=1"),
                    BOOT + EVENT.replace("Windows", "Linux"),
                    BOOT + EVENT.replace("calls=31", "calls=0")):
            with self.subTest(log=log), self.assertRaises(RuntimeError):
                check(log, complete=True)

    def test_no_terminal_or_alternate_execution(self):
        for line in ("desktop: builtin terminal opened", "shell-clock: start",
                     "compat offloaded to AP worker", "usb: RAM only:"):
            for suffix in ("", EVENT):
                with self.subTest(line=line, suffix=suffix), self.assertRaises(RuntimeError):
                    files["process"](BOOT + line + "\n" + suffix, complete=bool(suffix))

    def test_original_files_only(self):
        verify = files["verified"]
        payload = b"test"
        stamp = sha256(payload).hexdigest()
        with TemporaryDirectory() as root:
            source = Path(root) / "source"
            link = Path(root) / "link"
            source.write_bytes(payload)
            link.symlink_to(source)
            self.assertEqual(verify(source, 4, stamp), payload)
            for path, size in ((link, 4), (source, 5), (Path(root), 4)):
                with self.subTest(path=path, size=size), self.assertRaises(ValueError):
                    verify(path, size, stamp)
            source.write_bytes(b"Test")
            with self.assertRaises(ValueError):
                verify(source, 4, stamp)

    def test_manual_is_required_for_nroff_only(self):
        for profile, manual in (("nroff", None), ("xxd", Path("manual"))):
            with self.subTest(profile=profile), self.assertRaisesRegex(ValueError, "--manual"):
                files["prepare"](None, None, profile, manual)

    def test_exact_hex_dump(self):
        verify = files["verify_output"]
        correct = b"0007FF804F726269\n746120C2B7205769\n6E646F777320F09F\nAA900A\n"
        verify("xxd", correct)
        for changed in (correct.lower(), correct[:-1], correct.replace(b"\n", b""),
                        correct.replace(b"FF80", b"80FF"), correct + b"Ready\n"):
            with self.subTest(data=changed), self.assertRaises(RuntimeError):
                verify("xxd", changed)

    def test_manual_order_and_plain_text(self):
        verify = files["verify_output"]
        page = (b"VIMTUTOR(1)\nNAME\nstart the Vim tutor on a scratch copy\nSYNOPSIS\n"
                b"DESCRIPTION\noriginal is never changed\n" + b"words " * 140 +
                b"\nOPTIONS\nENVIRONMENT\nNOTES\nSEE ALSO\nVIMTUTOR(1)\n")
        verify("nroff", page)
        for changed in (page[:-14], b"\x1b[0m" + page, b".TH VIMTUTOR 1\n" + page,
                        page.replace(b"NOTES\nSEE ALSO", b"SEE ALSO\nNOTES"),
                        page.replace(b"words " * 140, b"")):
            with self.assertRaises(RuntimeError):
                verify("nroff", changed)


if __name__ == "__main__":
    unittest.main()
