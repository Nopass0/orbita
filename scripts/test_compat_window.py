"""Validate the GUI guest test inputs and frame checks offline."""
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

HERE = Path(__file__).parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    window = runpy.run_path(str(HERE / "qemu-compat-window.py"))


class WindowFixture(unittest.TestCase):
    def test_window_document_requires_the_real_tail_and_unchanged_inputs(self):
        from hashlib import sha256

        program = b"MZ static test data"
        digest = sha256(program).hexdigest()
        document, reply = window["document_data"](digest)
        self.assertEqual(document[16384:], reply)
        self.assertNotIn(reply, document[:16384])
        self.assertNotIn(reply, program)
        self.assertNotEqual(reply, window["document_data"](sha256(program + b"x").hexdigest())[1])
        files = {"drop/source.txt": document, "drop/unshared.txt": window["HIDDEN"],
                 "approved": reply, "viewer.exe": program}
        check = window["check_document_files"]
        with patch("builtins.print"):
            check(files.__getitem__, digest)
        for name in files:
            changed = {**files, name: files[name][:-1] + b"!"}
            with self.subTest(name=name), self.assertRaises(RuntimeError):
                check(changed.__getitem__, digest)

    def test_direct_win64_commands_and_source_integrity(self):
        from hashlib import sha256

        command = window["review_command"]
        for name in ("window.exe", "w64devkit.exe", "nsis.exe"):
            self.assertEqual(command(name, False), "compat open " + name)
            self.assertEqual(command(name, True), "run " + name)
            self.assertEqual(command(name, True, bare=True), "./" + name)
        self.assertEqual(command("window32.exe", False, bare=True), "compat open window32.exe")
        data = b"MZ input"
        digest = sha256(data).hexdigest()
        with patch("builtins.print"):
            window["check_source"]({"sample": data}.__getitem__, "sample", digest)
        with self.assertRaisesRegex(RuntimeError, "executable changed"):
            window["check_source"](lambda _: data + b"x", "sample", digest)

    def test_wrong_size_digest_and_links_stop_before_guest_media_creation(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "input"
            for length in [39055, 39056, 39057]:
                source.write_bytes(b"MZ" + bytes(length - 2))
                with self.assertRaises(ValueError):
                    window["prepare_launcher"](source, root)
            link = root / "alias"
            link.symlink_to(source)
            with self.assertRaises(ValueError):
                window["prepare_launcher"](link, root)
            self.assertFalse((root / "w64devkit.exe").exists())

    def test_wizard_requires_verified_sources_and_guest_bytes(self):
        fixture = runpy.run_path(str(HERE / "build-compat-nsis.py"))
        with TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "sample"
            out = root / "checked"
            for n in (7167, 7168, 7169):
                source.write_bytes(b"MZ" + bytes(n - 2))
                with self.assertRaises(ValueError):
                    window["prepare_wizard"](source, root)
            self.assertFalse((root / "nsis.exe").exists())
            ui = root / "Contrib/UIs/ui.c"
            ui.parent.mkdir(parents=True)
            for data in (b"unverified", bytes(32769)):
                ui.write_bytes(data)
                with self.assertRaises(ValueError):
                    fixture["source_files"](root, out)
            self.assertFalse(out.exists())

    def test_wizard_page_marker_requires_exact_page_and_real_caption(self):
        window["check_page"]("nsis user interface - testing page 102", 102)
        for text in ("nsis 102", "testing 102", "nsis testing 1020", "nsis testing 104"):
            with self.assertRaises(RuntimeError):
                window["check_page"](text, 102)

    def test_button_row_requires_a_single_bounded_highlight(self):
        def locate(y_ranges):
            frame = bytearray(192 * 160 * 3)
            for y0, y1 in y_ranges:
                for y in range(y0, y1):
                    start = (y * 192 + 30) * 3
                    frame[start:start + 120 * 3] = bytes((48, 118, 229)) * 120
            return window["button_row"]((192, 160, frame), (30, 10, 150, 150))

        self.assertEqual(locate([(70, 116)]), 93)
        for bad in ([], [(30, 35)], [(10, 120)], [(30, 52), (102, 124)]):
            with self.assertRaises(RuntimeError):
                locate(bad)

    def test_faults_and_reboots_do_not_pass(self):
        with TemporaryDirectory() as temp:
            log = Path(temp) / "serial"
            for fault in ("PANIC:", "Exception Type", "UEFI entry reached"):
                log.write_text("UEFI entry reached\n" + fault)
                with self.assertRaises(RuntimeError):
                    window["verify_guest"](log)
            log.write_text("UEFI entry reached\n")
            window["verify_guest"](log)


if __name__ == "__main__":
    unittest.main()
