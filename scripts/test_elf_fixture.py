"""Tests for the opt-in port image, requiring no network or downloaded binaries."""
import hashlib
import io
from unittest.mock import patch
import runpy
import tarfile
import tempfile
import unittest
from pathlib import Path

fixture = runpy.run_path(str(Path(__file__).with_name("elf-fixture.py")))


class PortableFixture(unittest.TestCase):
    def test_serial_status_must_be_complete(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        success = "Orbita OS: autorun3 elf-probe exit=0 ring3"
        for length in range(len(success)):
            self.assertFalse(runner["finished"](success[:length]))
        self.assertTrue(runner["finished"](success))
        self.assertTrue(runner["finished"](success.replace("=0", "=1")))

    def test_bootstrap_has_no_prepared_compiler_or_library(self):
        for name in ("bootstrap", "node-online", "bun-online"):
            profiles, commands = fixture["script"](name)
            self.assertEqual(profiles, [])
            self.assertTrue(all(cmd[0] == "@elf" for cmd in commands))

    def test_profiles_select_pinned_dependencies(self):
        for name in ("base", "node", "bun", "tcp", "compiler"):
            profiles, _ = fixture["script"](name)
            packages = list(fixture["catalog"](profiles))
            self.assertIn("musl", [p[0] for p in packages])
            self.assertEqual(len(packages), len({p[0] for p in packages}))
            self.assertTrue(all(len(p[2]) == 64 and p[1] > 0 for p in packages))
            self.assertLess(sum(p[1] for p in packages), 160 << 20)

    def test_engine_archives_use_the_unmodified_guest_installer_inputs(self):
        for name in ("chromium", "servo"):
            profiles, commands = fixture["script"](name)
            self.assertEqual(commands[0], ["@profile", name])
            self.assertEqual(commands[-1][-1], "--version")
            refs = list(fixture["catalog"](profiles))
            self.assertIn(name, {item[0] for item in refs})
            self.assertLess(sum(p[1] for p in refs), 192 << 20)
            self.assertGreater(len(refs), 10)

    def test_network_cache_rejects_extra_bytes_and_never_publishes_partial_input(self):
        data = b"source" * 50000
        sha = hashlib.sha256(data).hexdigest()
        url = "https://dl-cdn.alpinelinux.org/large.apk"
        with tempfile.TemporaryDirectory() as tmp:
            for damaged in (data[:-1], data + b"1"):
                with patch("urllib.request.urlopen", return_value=io.BytesIO(damaged)):
                    with self.assertRaises(ValueError):
                        fixture["download"](Path(tmp), len(data), sha, url)
                self.assertEqual(list(Path(tmp).iterdir()), [])
            with patch("urllib.request.urlopen", return_value=io.BytesIO(data)):
                p = fixture["download"](Path(tmp), len(data), sha, url)
            self.assertEqual(p.read_bytes(), data)

    def test_online_image_only_supplies_commands(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "online.tgz"
            fixture["archive"]("online", path, Path(work), False)
            with tarfile.open(path) as tar:
                self.assertEqual(tar.getnames(), ["test.args"])
                with tar.extractfile("test.args") as script:
                    self.assertIn(b"@elf\tinstall\tqjs\n", script.read())

    def test_cached_package_mismatch_cannot_trigger_execution_or_replacement(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "sample.apk"
            path.write_bytes(b"def")
            with self.assertRaisesRegex(ValueError, "incorrect size or hash"):
                fixture["download"](path.parent, 3, hashlib.sha256(b"abc").hexdigest(),
                                    "https://dl-cdn.alpinelinux.org/sample.apk")
            self.assertEqual(path.read_bytes(), b"def")
