"""Offline archive boundary checks. Never start a program from the package."""
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import platform
import shutil
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import discord_client as client


def package(*entries):
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w") as output:
        for name, value in entries:
            item = tarfile.TarInfo(name)
            if isinstance(value, bytes):
                item.mode = 0o755
                item.size = len(value)
                output.addfile(item, io.BytesIO(value))
            else:
                item.type, item.linkname = value
                output.addfile(item)
    raw.seek(0)
    return raw


class Inventory(unittest.TestCase):
    def test_pinned_origin_size_and_actual_file_are_checked_before_decompression(self):
        digest = hashlib.sha256(b"expected").hexdigest()
        for override, actual in [({"host": "other.invalid"}, b"expected"),
                                 ({"bytes": 7}, b"expected"),
                                 ({"sha256": "0" * 64}, b"expected"), ({}, b"tampered")]:
            def download(url, hosts, path, limit):
                self.assertEqual(url, "https://stable.dl2.discordapp.net/distro/app/stable/linux/x64/1.0.177/full.distro")
                self.assertEqual(hosts, ("stable.dl2.discordapp.net",))
                self.assertEqual(limit, 192 << 20)
                path.write_bytes(actual)
                return dict(host=client.HOST, bytes=8, sha256=digest) | override

            with patch.object(client.upstream, "download", download), patch.object(client, "SHA256", digest), \
                    patch.object(client, "unpack") as unpack, self.assertRaises(ValueError):
                client.inspect()
            unpack.assert_not_called()

    def test_no_member_name_or_link_is_a_host_path(self):
        for raw in [package(("/bin/client", b"bad")), package(("root/../member", b"bad")),
                    package(("root/code", b"1"), ("./root/code", b"2")),
                    package(("tool", (tarfile.CHRTYPE, ""))),
                    package(("app", (tarfile.SYMTYPE, "/bin/true"))),
                    package(("app", (tarfile.LNKTYPE, "member"))),
                    package(("resc", b"#! /bin/sh\n")),
                    package(("root/app", b"\x7fELF")),
                    package(("host/resources.pak", b"1"), ("second/resources.pak", b"2"))]:
            with tempfile.TemporaryDirectory() as location, self.assertRaises(ValueError):
                client.inventory(raw, Path(location))
            self.assertFalse(Path(location).exists())

    def test_budgets_stop_before_image_inspection(self):
        for name in ("FILES", "IMAGES", "UNPACKED"):
            raw = package(("app", b"\x7fELF" + bytes(32)))
            with tempfile.TemporaryDirectory() as location, patch.object(client, name, 0), \
                    patch.object(client, "inspect_image") as inspect, self.assertRaises(ValueError):
                client.inventory(raw, Path(location))
            inspect.assert_not_called()

    @unittest.skipUnless(importlib.util.find_spec("brotli"), "requires python3-brotli")
    def test_finished_stream_and_unpacked_budget_are_mandatory(self):
        import brotli
        data = brotli.compress(b"test" * 8192)
        with tempfile.TemporaryDirectory() as location:
            file = Path(location) / "stream"
            file.write_bytes(data[:-1])
            with self.assertRaises((ValueError, brotli.error)):
                client.unpack(file, io.BytesIO())
            file.write_bytes(data)
            with patch.object(client, "UNPACKED", 100), self.assertRaises(ValueError):
                client.unpack(file, io.BytesIO())
            file.write_bytes(data + b"unexpected")
            with self.assertRaises((ValueError, brotli.error)):
                client.unpack(file, io.BytesIO())

    @unittest.skipUnless(importlib.util.find_spec("brotli") and shutil.which("readelf")
                         and platform.machine() == "x86_64" and Path("/bin/true").is_file(),
                         "requires the Linux audit tools")
    def test_real_brotli_tar_and_dynamic_headers_without_running_the_image(self):
        import brotli
        # Exercise the desktop reader without executing this test image.
        image = Path("/bin/true").read_bytes().ljust((1 << 20) + 1, b"\0")
        raw = package(("bundle", (tarfile.DIRTYPE, "")), ("bundle/sample", image),
                      ("bundle/resources.pak", b"data"), ("bundle/script", b"#!/bin/sh\n"),
                      ("bundle/alias", (tarfile.SYMTYPE, "/not/part/of/the/archive")))
        compressed = brotli.compress(raw.read(), quality=1)
        digest = hashlib.sha256(compressed).hexdigest()
        seen = []

        def download(url, hosts, path, limit):
            seen.append(path)
            path.write_bytes(compressed)
            return dict(host=client.HOST, bytes=len(compressed), sha256=digest)

        with patch.object(client.upstream, "download", download), patch.object(client, "SHA256", digest):
            report = client.inspect()
        self.assertFalse(seen[0].parent.exists())
        (app,) = report["images"]
        self.assertEqual(app["sha256"], hashlib.sha256(image).hexdigest())
        pages = b"".join(hashlib.sha256(image[i:i+4096]).digest() for i in range(0, len(image), 4096))
        self.assertEqual(app["page_table_sha256"], hashlib.sha256(pages).hexdigest())
        self.assertEqual(report["counts"]["links"], 1)
        self.assertEqual(report["resources"]["resources.pak"]["sha256"], hashlib.sha256(b"data").hexdigest())
        self.assertFalse(report["launched"])
        self.assertEqual(app["role"], "program")
        self.assertIn("libc.so.6", app["needed"])
        self.assertEqual(app["reader"]["profile"], "desktop")
        self.assertIn(app["reader"]["result"], {"ranges", "declined"})
        self.assertRegex(app["reader"]["reader_sha256"], r"^[0-9a-f]{64}$")
        self.assertNotIn("archive", json.dumps(report["images"]))
        self.assertNotIn("/not/part/", json.dumps(report))
