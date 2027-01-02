"""Desktop Core must be the reviewed pair and only enter the requested guest."""
import base64
from hashlib import sha256
import io
import json
from pathlib import Path
import stat
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import brotli
from discord_linux import core, core_inventory, guest, image, run


def distribution(extra=(), *, exclude=None, reviewed=False):
    regular = [("delta_manifest.json", b"index"), ("files/core.asar", b"archive"),
               ("files/index.js", b"entry")]
    if reviewed:
        regular = [("delta_manifest.json", bytes(21008)), ("files/core.asar", bytes(2171168)),
                   ("files/index.js", bytes(41)), ("files/package.json", bytes(91))]
        regular.extend((f"files/assets/icons/{i}.svg", bytes(size))
                       for i, size in enumerate((1081, 2403)))
        regular.extend((f"files/assets/icons/other/{i}.ico", bytes(15086)) for i in range(11))
        regular.extend((f"files/assets/icons/set/size/{i}.png", b"\x89PNG\r\n\x1a\n" + bytes(632 + (i < 94)))
                       for i in range(139))
    raw = io.BytesIO()
    with tarfile.open(mode="w", fileobj=raw) as archive:
        for name, data in regular + list(extra):
            if name == exclude:
                continue
            member = tarfile.TarInfo(name)
            if data is None:
                member.type = tarfile.SYMTYPE
                member.linkname = "ignored"
                archive.addfile(member)
            else:
                member.size = len(data)
                archive.addfile(member, io.BytesIO(data))
    raw.seek(0)
    return raw


class Module(unittest.TestCase):
    def test_fixed_inventory_drops_arbitrary_paths_contents_and_targets(self):
        raw = distribution([("files/user-data/hidden.node", b"\x7fELFprivate"),
                            ("files/sensitive.link", None)])
        report = core_inventory.inventory(raw)
        self.assertEqual(report["counts"]["links"], 1)
        self.assertFalse(report["launched"])
        self.assertEqual(report["entries"][-1], dict(shape=["files", "other", "other"],
                                                   depth=3, suffix=".node", bytes=11, kind="native"))
        with self.assertRaises(ValueError):
            core.members(distribution([("files/user-data/hidden.node", b"\x7fELFprivate")]))
        for hidden in ("user-data", "hidden", "private", "sensitive", "ignored"):
            self.assertNotIn(hidden, json.dumps(report))

    def test_approved_release_url_and_full_hash_precede_brotli(self):
        original = brotli.compress(distribution(reviewed=True).read(), quality=1)
        digest = sha256(original).hexdigest()

        def download(url, hosts, path, limit):
            self.assertEqual(url, "https://stable.dl2.discordapp.net/distro/app/stable/linux/x64/"
                                  "1.0.177/discord_desktop_core/1/full.distro")
            self.assertEqual(hosts, ("stable.dl2.discordapp.net",))
            self.assertEqual(limit, core.PACKED)
            path.write_bytes(data)
            return dict(bytes=len(data), host=core.HOST, sha256=digest)

        with patch.object(core.upstream_apps, "download", download), patch.object(core, "SHA256", digest):
            data = original
            with tempfile.TemporaryDirectory() as root:
                files = core.fetch(Path(root))
            self.assertEqual(files["discord_desktop_core/index.js"], bytes(41))
            self.assertEqual(files["discord_desktop_core/core.asar"], bytes(2171168))
            self.assertEqual(json.loads(files["installed.json"]), {"discord_desktop_core": {"installedVersion": 1}})
            self.assertEqual(len(files), 156)
            data = bytes(len(original))
            with tempfile.TemporaryDirectory() as root, patch.object(core.client, "unpack") as unpack:
                with self.assertRaises(ValueError):
                    core.fetch(Path(root))
                unpack.assert_not_called()

    def test_other_host_build_cannot_download_the_module(self):
        for key in ("VERSION", "HOST", "SHA256"):
            with patch.object(core.client, key, "other"), patch.object(core.upstream_apps, "download") as download:
                with self.assertRaises(ValueError):
                    core.fetch(Path("unused"))
                download.assert_not_called()

    def test_nested_inventory_keeps_the_archive_budget_and_closed_install_list(self):
        extras = [(f"files/tree/leaf-{n}.js", b"a") for n in range(67)]
        report = core_inventory.inventory(distribution(extras))
        self.assertEqual(report["counts"]["regular"], 70)
        self.assertEqual(len(report["entries"]), 70)
        self.assertNotIn("leaf-", json.dumps(report))
        self.assertFalse(report["launched"])
        with patch.object(core.client, "FILES", 69), self.assertRaisesRegex(ValueError, "member limit"):
            core_inventory.inventory(distribution(extras))
        with self.assertRaisesRegex(ValueError, "unreviewed Desktop Core layout"):
            core.members(distribution(extras))

    def test_core_archive_cannot_install_unknown_linked_or_missing_entries(self):
        for name, data in (("files/other", b"unexpected"), ("files/lib.node", b"\x7fELF"),
                           ("files/manifest.json", b"#!x"), ("files/core.asar", None),
                           ("files/package.json", None), ("not-in-root", b"wrong")):
            with self.assertRaises(ValueError):
                core.members(distribution([(name, data)]))
        for skip in ("files/index.js", "files/core.asar"):
            with self.assertRaises(ValueError):
                core.members(distribution(exclude=skip))

    def test_nested_resources_keep_their_paths_and_cannot_supply_code(self):
        original = "files/assets/icons/set/size/0.png"
        modules = core.members(distribution(reviewed=True))
        self.assertIn("discord_desktop_core/assets/icons/set/size/0.png", modules)
        self.assertNotIn("discord_desktop_core/0.png", modules)
        self.assertNotIn("delta_manifest.json", modules)
        with self.assertRaises(ValueError):
            core.members(distribution(exclude=original, reviewed=True))
        for name, data in ((original, bytes(641)), (original, b"\x7fELF" + bytes(637)),
                           ("files/assets/../set/size/0.png", bytes(641)),
                           ("files/assets/icons/set/size/0.png", None)):
            with self.assertRaises(ValueError):
                core.members(distribution([(name, data)], exclude=original, reviewed=True))
        for name in ("alternate.node", "other.js", "unknown.so"):
            with self.assertRaises(ValueError):
                core.members(distribution([("files/assets/icons/other/" + name, bytes(15086))],
                                          exclude="files/assets/icons/other/0.ico", reviewed=True))

    def test_only_the_explicit_mode_installs_private_unprivileged_files(self):
        modules = core.members(distribution(reviewed=True))
        for layout in ("full", "core"):
            target = io.BytesIO()
            with patch.object(image, "validated", return_value={}), patch.object(core, "fetch", return_value=modules) as fetch:
                image.append(io.BytesIO(), target, layout)
            self.assertEqual(fetch.call_count, int(layout == "core"))
            target.seek(0)
            staged = {}
            while True:
                self.assertEqual(target.read(6), b"070701")
                row = [int(target.read(8), 16) for _ in range(13)]
                name = target.read(row[11])[:-1].decode()
                target.read(-target.tell() % 4)
                if name == "TRAILER!!!":
                    break
                self.assertEqual(row[2:4], [1000, 1000])
                self.assertIn(row[1], (stat.S_IFDIR | 0o700, stat.S_IFREG | 0o600))
                if stat.S_ISREG(row[1]):
                    staged["/" + name] = target.read(row[6])
                target.read(-target.tell() % 4)
            expected = {"/" + str(core.DIRECTORY / path): data for path, data in modules.items()}
            if layout == "core":
                self.assertLessEqual({str(path) for path in guest.CORE_WATCH.values()}, staged.keys())
                self.assertEqual(staged, expected)
            else:
                self.assertEqual(staged, {})

    def test_only_linux_with_the_reviewed_module_can_report_its_open(self):
        for mode in run.CORE:
            self.assertEqual(run.layout(mode), "core")
            data = dict(jitless=mode == "core_jitless", layout="core", open_ms={"program": 0, "core_archive": 3},
                        present_ms={"configuration": 0, "profile": 0, "modules": 0},
                        window_ms=None, frame_ms=None, observed_ms=20, exit_code=1)
            raw = b"LINUX1 " + base64.b64encode(json.dumps(data).encode()) + b" \n"
            fields, frame = run.checked(raw, mode)
            self.assertIsNone(frame)
            self.assertEqual(fields["open_ms"]["core_archive"], 3)
            with self.assertRaises(ValueError):
                run.checked(raw, "default")
            del data["layout"]
            raw = b"LINUX1 " + base64.b64encode(json.dumps(data).encode()) + b" \n"
            with self.assertRaises(ValueError):
                run.checked(raw, "jitless" if data["jitless"] else "default")
