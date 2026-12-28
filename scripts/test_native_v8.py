"""Offline contracts for the desktop / live / installer V8 selection."""
import os
from pathlib import Path
import runpy
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import check_v8_client as client
import check_v8_native as linked
import native_v8 as v8


class NativeV8(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.cache = self.root / "output"
        self.enterContext(patch.object(v8, "CACHE", self.cache))
        self.enterContext(patch.dict(os.environ, {"ORBITA_V8_NATIVE": "", "ORBITA_V8_CACHE": ""}))
        self.enterContext(patch.object(v8.platform, "system", return_value="Linux"))
        self.enterContext(patch.object(v8.platform, "machine", return_value="x86_64"))

    def test_linked_sdk_check_requires_the_client_inside_a_browser_payload(self):
        def pack(data, meta=b"name=browser\nrequires=ring3\n"):
            return (b"ORBEXEC\0" + struct.pack("<IIII", 1, 1, len(meta), len(data)) + meta + data)

        payload = b"ORBIMG\x01\x01" + b"\0".join(linked.SDK_RUNTIME)
        linked.inspect_sdk(pack(payload))
        invalid = [b"", pack(payload)[:-1], pack(payload) + b"x",
                   pack(payload[1:]), pack(payload, b"name=test\nrequires=ring3"),
                   pack(payload, b"name=browser\nname=browser\nrequires=ring3\n"),
                   pack(payload, b"name=browser\nrequires=ring0")]
        invalid.extend(pack(payload.replace(marker, b"")) for marker in linked.SDK_RUNTIME)
        invalid.extend(pack(payload + marker) for marker in linked.SDK_LEGACY)
        for data in invalid:
            with self.assertRaises(ValueError):
                linked.inspect_sdk(data)

    def test_test_transport_output_cannot_replace_a_package_or_existing_binary(self):
        host = self.root / "host"
        host.write_bytes(b"keep")
        for path in [host, self.root / "v8-engine.ORBIMG", self.root / "browser.orbpkg"]:
            with self.assertRaises(ValueError):
                client.build(path, self.cache)
        self.assertEqual(host.read_bytes(), b"keep")

    def test_browser_header_matches_the_standalone_worker_and_is_part_of_cache_key(self):
        fixture = runpy.run_path(str(v8.SCRIPTS / "v8-fixture.py"))
        header = v8.bootstrap()
        self.assertEqual(header, fixture["dom_header"]())
        self.assertNotEqual(v8.key(header), v8.key(header + b" "))

    def test_explicit_worker_then_environment_precede_build_on_all_platforms(self):
        manual = self.root / "one.orbimg"
        second = self.root / "two.orbimg"
        expected = v8.browser_source() + b"\0"
        manual.write_bytes(b"manual" + expected)
        second.write_bytes(b"second" + expected)
        os.environ["ORBITA_V8_NATIVE"] = str(second)
        with patch.object(v8, "bootstrap", side_effect=AssertionError):
            self.assertEqual(v8.select(manual), manual.resolve())
            self.assertEqual(v8.select(), second.resolve())
            for wrong in [self.root / "absent.orbimg", self.root / "one.tgz", self.root]:
                with self.assertRaises(ValueError):
                    v8.select(wrong)
        link = self.root / "link.orbimg"
        try:
            link.symlink_to(manual)
        except OSError:
            return  # Unprivileged Windows cannot always create this link.
        with self.assertRaises(ValueError):
            v8.select(link)

    def test_explicit_and_cached_workers_must_match_the_whole_dom(self):
        source = v8.browser_source()
        changed = bytearray(source)
        changed[len(source) // 2] ^= 1
        path = self.root / "standalone.orbimg"
        with patch.object(v8, "compile_worker", side_effect=AssertionError):
            for contents in (b"", source, source + b"x\0", changed + b"\0", source[1:] + b"\0"):
                path.write_bytes(contents)
                with self.assertRaisesRegex(ValueError, "browser source mismatch"):
                    v8.select(path)
                with patch.dict(os.environ, {"ORBITA_V8_NATIVE": str(path)}):
                    with self.assertRaisesRegex(ValueError, "browser source mismatch"):
                        v8.select()

            self.cache.mkdir()
            cached = self.cache / (v8.key(v8.bootstrap()) + ".orbimg")
            cached.write_bytes(changed + b"\0")
            cached.with_suffix(".sha256").write_text(v8.digest(cached) + "\n", encoding="ascii")
            with self.assertRaisesRegex(ValueError, "browser source mismatch"):
                v8.select()

    def test_stale_new_build_is_never_published_or_executed(self):
        def stale(output, *_):
            output.write_bytes(b"ORBIMG" + b"old DOM\0")
        with patch.object(v8, "compile_worker", side_effect=stale), patch("subprocess.run") as run:
            with self.assertRaisesRegex(ValueError, "browser source mismatch"):
                v8.select()
            self.assertEqual(list(self.cache.iterdir()), [])
            run.assert_not_called()

    def test_automatic_compile_reuses_only_an_intact_worker_and_receipt(self):
        downloads = self.root / "downloads"
        os.environ["ORBITA_V8_CACHE"] = str(downloads)

        def compile_worker(output, header, cache, builder):
            self.assertEqual(cache, downloads)
            self.assertEqual(builder, ["builder"])
            self.assertEqual(header, v8.bootstrap())
            output.write_bytes(b"worker" + v8.browser_source() + b"\0")

        with patch.object(v8, "compile_worker", side_effect=compile_worker) as build:
            image = v8.select(builder=["builder"])
            self.assertEqual(image.parent, self.cache)
            receipt = image.with_suffix(".sha256")
            self.assertEqual(receipt.read_bytes(), (v8.digest(image) + "\n").encode())
            self.assertEqual(v8.select(), image)
            image.write_bytes(b"edited")
            with self.assertRaisesRegex(ValueError, "mismatch"):
                v8.select()
            image.write_bytes(b"worker" + v8.browser_source() + b"\0")
            receipt.write_bytes(b"0" * 64 + b"\n")
            with self.assertRaisesRegex(ValueError, "mismatch"):
                v8.select()
            build.assert_called_once()

    def test_broken_import_or_verification_never_publishes_worker(self):
        def fail(output, *_):
            output.write_bytes(b"incomplete")
            raise subprocess.CalledProcessError(1, ["builder", "verify"])

        with patch.object(v8, "compile_worker", side_effect=fail):
            with self.assertRaises(subprocess.CalledProcessError):
                v8.select()
        self.assertEqual(list(self.cache.iterdir()), [])

    def test_host_compiler_invokes_import_then_verify_without_executing_the_worker(self):
        output = self.root / "test.orbimg"
        source = self.root / "compiled"
        with patch.dict(v8.STATIC, compile_worker=lambda *a, **k: source), \
                patch.object(v8.subprocess, "run") as run:
            v8.compile_worker(output, b"header", self.root / "downloads", ["builder"])
        self.assertEqual([c.args[0] for c in run.call_args_list],
                         [["builder", "import", source, output], ["builder", "verify", output]])
        for call in run.call_args_list:
            self.assertTrue(call.kwargs["check"])
            self.assertEqual(call.kwargs["cwd"], v8.ROOT)

    def test_uncached_non_linux_or_cross_architecture_requires_local_image(self):
        with patch.object(v8, "compile_worker", side_effect=AssertionError):
            for system, arch in [("Windows", "AMD64"), ("Linux", "aarch64")]:
                with patch.object(v8.platform, "system", return_value=system), \
                        patch.object(v8.platform, "machine", return_value=arch):
                    with self.assertRaisesRegex(ValueError, "ORBITA_V8_NATIVE"):
                        v8.select()


if __name__ == "__main__":
    unittest.main()
