"""Offline release probes. These tests never contact a distribution server."""
import gzip
import hashlib
import io
import json
from pathlib import Path
from types import SimpleNamespace
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import upstream_apps as apps


class Release(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.file = self.root / "release"
        self.host = "repo.yandex.ru"
        self.index = ("Package: yandex-browser-stable\nArchitecture: amd64\n"
                      "Filename: pool/main/y/browser_1.amd64.deb\n"
                      "Size: 12\nSHA256: " + "a" * 64 + "\n")

    def test_redirects_stay_on_https_vendor_origins(self):
        for url, hosts, _ in apps.OFFICIAL.values():
            self.assertTrue(apps.allowed(url, hosts))
        for url in ("http://repo.yandex.ru", "https://repo.yandex.ru.evil.example",
                    "https://repo.yandex.ru@evil.example/", "https://evil.example@repo.yandex.ru",
                    "file:///home/user/test", "https://repo.yandex.ru:80/",
                    "https://notrepo.yandex.ru", "https://repo.yandex.ru\\evil.example"):
            with self.subTest(url=url), self.assertRaises(ValueError):
                apps.Redirect([self.host]).redirect_request(None, None, 302, "", {}, url)
        self.assertEqual(apps.allowed("https://stable.dl2.discordapp.net/file.deb",
                                      apps.OFFICIAL["discord"][1]), "stable.dl2.discordapp.net")

    def test_download_bounds_apply_even_without_a_length(self):
        for i, (size, payload) in enumerate(((None, b""), (None, b"abcd"), ("3", b"ab"),
                                              ("4", b"xyz"), ("3", b"abc"), (None, b"abc"))):
            data = io.BytesIO(payload)
            data.geturl = lambda: apps.BASE
            data.headers = {} if size is None else {"Content-Length": size}
            data.status = 200
            with patch.object(apps, "build_opener") as build:
                build.return_value.open.return_value = data
                path = self.root / str(i)
                if i < 4:
                    with self.assertRaises(ValueError):
                        apps.download(apps.BASE, [self.host], path, 3)
                else:
                    row = apps.download(apps.BASE, [self.host], path, 3)
                    self.assertEqual(row["sha256"], hashlib.sha256(payload).hexdigest())
                    self.assertEqual(path.read_bytes(), payload)

    def test_index_selects_only_an_amd64_package_with_a_digest_and_bounded_path(self):
        self.file.write_bytes(gzip.compress((self.index.replace("amd64", "i386") + "\n"
                                             + self.index).encode()))
        self.assertEqual(apps.yandex_entry(self.file),
                         (apps.BASE + "pool/main/y/browser_1.amd64.deb", 12, "a" * 64))
        for old, new in (("pool/main", "pool/../escape"), ("pool/", "//other.example/"),
                         ("amd64", "arm64"), ("Size: 12", "Size: 0"),
                         ("Size: 12", "Size: 1\nSize: 2"), ("SHA256:", "X:"),
                         ("a" * 64, "z" * 64), ("pool/main", "pool/%2e%2e")):
            self.file.write_bytes(gzip.compress(self.index.replace(old, new).encode()))
            with self.subTest(value=new), self.assertRaises(ValueError):
                apps.yandex_entry(self.file)

    def test_index_disagreement_blocks_the_static_reader(self):
        def fetch(url, hosts, path, limit):
            if path.suffix == ".gz":
                path.write_bytes(gzip.compress(self.index.encode()))
            return dict(host=self.host, bytes=12, sha256="b" * 64)
        with patch.object(apps, "download", fetch), patch.object(apps, "inspect_deb") as reader:
            with self.assertRaisesRegex(ValueError, "disagree"):
                apps.inspect("yandex", {}, None)
            reader.assert_not_called()

    def test_desktop_only_streams_the_named_regular_file(self):
        for name, valid in (("Telegram/Telegram", True), ("Telegram/Updater", False),
                            ("../Telegram/Telegram", False)):
            payload = b"\x7fELF\x02\x01" + bytes(12) + b"\x3e\x00" + b"probe"
            entry = tarfile.TarInfo(name)
            entry.size = len(payload)
            with tarfile.open(self.file, "w:xz") as out:
                out.addfile(entry, io.BytesIO(payload))
            if valid:
                self.assertEqual(apps.desktop(self.file)["executable_sha256"],
                                 hashlib.sha256(payload).hexdigest())
            else:
                with self.assertRaises(ValueError):
                    apps.desktop(self.file)
            self.assertEqual(list(self.root.iterdir()), [self.file])

    def test_android_reads_only_a_manifest_and_counts_dex(self):
        with ZipFile(self.file, "w") as apk:
            apk.writestr("AndroidManifest.xml", b"header")
            apk.writestr("classes.dex", b"123")
            apk.writestr("classes2.dex", b"4")
            apk.writestr("../x", b"unselected")
        with patch.object(apps.subprocess, "run", return_value=SimpleNamespace(
                stdout="org.telegram.messenger.web 1\n")) as exe:
            row = apps.android(self.file, "inspect-apk")
            self.assertEqual((row["dex_files"], row["dex_bytes"]), (2, 4))
            self.assertFalse(row["signature_verified"])
            self.assertEqual(exe.call_args.args[0], ["inspect-apk", "--manifest",
                                                      self.root / "AndroidManifest.xml"])
        self.assertEqual(len(list(self.root.iterdir())), 2)

    def test_report_cannot_claim_execution_or_replace_a_prior_result(self):
        args = ["discord", "--report", str(self.file)]
        with patch.object(apps, "inspect", side_effect=OSError("no network")):
            self.assertEqual(apps.main(args), 1)
            with self.assertRaises(FileExistsError):
                apps.main(args)
        self.assertEqual(json.loads(self.file.read_text()),
                         {"app": "discord", "failure": "OSError", "launched": False})


if __name__ == "__main__":
    unittest.main()
