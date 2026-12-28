"""Checks the upstream fixture contracts without running a third-party program."""
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

HERE = Path(__file__).parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    upstream = runpy.run_path(str(HERE / "qemu-compat-upstream.py"))


class UpstreamFixture(unittest.TestCase):
    def test_unknown_windows_images_are_rejected_before_writing_the_disk(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "untrusted"
            for profile, (_, size, _) in upstream["WINDOWS"].items():
                for length in (size - 1, size, size + 1):
                    source.write_bytes(b"MZ" + bytes(length - 2))
                    with self.assertRaises(ValueError):
                        upstream["prepare_windows"](source, root, profile)
                    self.assertEqual(list(root.iterdir()), [source])

    def test_manual_output_must_preserve_spacing_and_formatting_in_the_saved_file(self):
        from hashlib import sha256
        page = upstream["NROFF_PAGE"]
        verify = upstream["verify"]
        self.assertEqual(len(page), 232)
        self.assertEqual(sha256(page).hexdigest(),
                         "bf573bdeea520ab57fd9de981a79460993228f5fb0213ba53a12a036e40859c1")
        self.assertTrue(verify(page, "manual", "nroff"))
        self.assertFalse(verify(page, "usage", "nroff"))
        for changed in (page[:-1], page + b" ", page.replace(b"\x1b[4m", b""),
                        page.replace(b"\x1b[24m", b"\x1b[2J"), page.replace(b"  ", b" "),
                        b"orbita manual test\nsecond line\n"):
            self.assertFalse(verify(changed, "manual", "nroff"))
        self.assertEqual(upstream["commands"]("nroff", True),
                         (("usage", "compat run nroff.orbimg -h", 0),
                          ("manual", "compat run --stdin plain.1 nroff.orbimg -man", 0)))

    def test_symbols_require_real_decoding_and_distinct_status_on_bad_options(self):
        verify = upstream["verify"]
        expected = {"names": b"Math::add\nping\n",
                    "full": b"int __cdecl Math::add(int,int)\nvoid __cdecl ping(void)\n",
                    "usage": upstream["FILT_HELP"], "invalid": upstream["FILT_HELP"]}
        self.assertEqual(len(expected["usage"]), 182)
        self.assertEqual([(label, code) for label, _, code in upstream["CASES"]["filt"]],
                         [("names", 0), ("full", 0), ("usage", 0), ("invalid", 1)])
        for label, data in expected.items():
            self.assertTrue(verify(data, label, "filt"))
            for bad in (upstream["SYMBOLS"], data[:-1], data + b"\0", data.replace(b"\n", b"\r\n")):
                self.assertFalse(verify(bad, label, "filt"))
        self.assertFalse(verify(expected["names"], "full", "filt"))

    def test_hex_columns_decode_and_denial_each_require_exact_output(self):
        expected = {
            "columns": b"0007FF804F726269\n746120C2B7205769\n6E646F777320F09F\nAA900A\n",
            "decoded": "Orbita · Windows\n".encode("utf-8"),
            "tail": b"f09faa900a\n",
            "middle": b"4f7262697461\n",
            "denied": b"xxd: error opening input file: sample.bin\n",
        }
        self.assertEqual([label for label, _, _ in upstream["CASES"]["xxd"]], list(expected))
        for label, data in expected.items():
            for changed in [b"", data[:-1], data + data, data.lower(), data.upper(), b"not available\n"]:
                if changed != data:
                    self.assertFalse(upstream["verify"](changed, label, "xxd"))
            self.assertTrue(upstream["verify"](data, label, "xxd"))
            self.assertFalse(upstream["verify"](data, label, "w64"))
        self.assertFalse(upstream["verify"](expected["denied"], "bad", "xxd"))

    def test_previous_linux_and_windows_markers_are_disjoint(self):
        verify = upstream["verify"]
        for profile, line in (("w64", b"Version: 2026-09-15"),
                              ("gunzip", b"1.2.4 DECOMPRESS_ONLY"), ("config", b"0.35.0\n")):
            for other in upstream["CASES"]:
                self.assertEqual(verify(line, "version", other), profile == other)

    def test_config_reports_the_virtual_search_path_and_a_missing_dependency(self):
        verify = upstream["verify"]
        self.assertTrue(verify(b"/lib/pkgconfig;/share/pkgconfig\n", "search", "config"))
        self.assertFalse(verify(b"/usr/lib/pkgconfig\n", "search", "config"))
        self.assertTrue(verify(b"pkg-config: could not find package 'sample'\n", "missing", "config"))
        self.assertFalse(verify(b"0.35.0\n", "missing", "config"))
        self.assertEqual([c[2] for c in upstream["CASES"]["config"]], [0, 0, 1])

    def test_project_search_lists_only_the_explicit_snapshot(self):
        for imported, filename in [(False, "pkg-config.exe"), (True, "pkg-config.orbimg")]:
            cases = upstream["commands"]("project", imported)
            self.assertIn(("packages", f"compat run --input app.pc {filename} "
                           "--with-path=C: --list-package-names", 0), cases)
        verify = upstream["verify"]
        self.assertTrue(verify(b"app\n", "packages", "project"))
        for other in [b"", b"app.pc\n", b"lib\n", b"app\nlib\n", b"app\napp\n"]:
            self.assertFalse(verify(other, "packages", "project"))

    def test_project_dependency_not_selected_is_not_visible(self):
        verify = upstream["verify"]
        self.assertTrue(verify(b"3.7.2\n", "version", "project"))
        self.assertTrue(verify(b"-DORBITA=1 -lorbitmath -lm\n", "flags", "project"))
        self.assertTrue(verify(b"pkg-config: could not find package 'lib.pc'\n", "other", "project"))
        self.assertFalse(verify(b"9.9.9\n", "other", "project"))
        for _, cmd, _ in upstream["CASES"]["project"]:
            self.assertIn("--input app.pc ", cmd)
            self.assertNotIn("--input lib.pc ", cmd)
