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

    def test_telegram_android_redirect_is_limited_to_the_observed_cdn(self):
        hosts = apps.OFFICIAL["telegram-android"][1]
        self.assertEqual(apps.allowed("https://cdn4.telesco.pe/file", hosts), "cdn4.telesco.pe")
        for host in ("telesco.pe", "sub.cdn4.telesco.pe", "cdn4.telesco.pe.example", "other.example"):
            with self.assertRaises(ValueError):
                apps.allowed("https://" + host + "/file", hosts)
        with self.assertRaises(ValueError):
            apps.allowed("https://cdn4.telesco.pe/file", apps.OFFICIAL["telegram-linux"][1])

    def test_android_checks_package_size_root_dex_and_abis_without_extracting_files(self):
        with ZipFile(self.file, "w") as apk:
            apk.writestr("AndroidManifest.xml", b"header")
            apk.writestr("classes.dex", b"123")
            apk.writestr("classes2.dex", b"4")
            apk.writestr("lib/arm64-v8a/libx.so", b"unselected")
            apk.writestr("other/classes.dex", b"unselected")
        valid = (f"org.telegram.messenger.web 1 (19) · {self.file.stat().st_size} bytes\n"
                 "DEX 2 · ABI arm64-v8a\nActivity extra\n")
        with patch.object(apps.subprocess, "run", return_value=SimpleNamespace(stdout=valid)) as exe:
            row = apps.android(self.file, "inspect-apk")
            self.assertEqual((row["dex_files"], row["dex_bytes"]), (2, 4))
            self.assertEqual((row["version_code"], row["abis"]), (19, ["arm64-v8a"]))
            self.assertFalse(row["signature_verified"])
            self.assertEqual(exe.call_args.args[0], ["inspect-apk", "--manifest-at", self.file])
        self.assertEqual(list(self.root.iterdir()), [self.file])
        for bad in (valid.replace("DEX 2", "DEX 1"), valid.replace("arm64-v8a", "-"),
                    valid.replace(".web", ".fake"), valid.replace(" bytes", "0 bytes"),
                    valid.replace("(19)", "(-1)"), "bad\n" + valid):
            with patch.object(apps.subprocess, "run", return_value=SimpleNamespace(stdout=bad)), \
                    self.assertRaises(ValueError):
                apps.android(self.file, "inspect-apk")

    def test_android_v2_checks_reader_success_and_the_entire_download_digest(self):
        cert, digest = "a" * 64, "b" * 64
        ok = f"APK v2 verified · Certificate SHA-256 {cert}\nFile SHA-256 {digest}\n"

        def verify(stdout=ok, stderr="", code=0, expected=digest):
            result = SimpleNamespace(returncode=code, stdout=stdout, stderr=stderr)
            with patch.object(apps.subprocess, "run", return_value=result) as call:
                verdict = apps.verify_android(self.file, "reader", expected)
                self.assertEqual(call.call_args.args[0], ["reader", "--signature-at", self.file])
                return verdict

        self.assertEqual(verify(), dict(signature_verified=True, signature_status="v2",
                                       certificate_sha256=cert))
        self.assertEqual(verify("", "private reason", 1),
                         dict(signature_verified=False, signature_status="not_accepted"))
        for opts in (dict(stdout=ok * 2), dict(stdout=ok.replace(cert, "123")), dict(stdout=""),
                     dict(stderr="warning"), dict(code=1), dict(code=2, stdout=""),
                     dict(expected="c" * 64), dict(stdout=ok.replace(digest, digest.upper()))):
            with self.assertRaises(ValueError):
                verify(**opts)

    def test_unaccepted_signature_preserves_the_manifest_but_fails_the_job(self):
        value = dict(signature_verified=False, status="manifest_only", dex_files=4)
        with patch.object(apps, "inspect", return_value=value):
            self.assertEqual(apps.main(["telegram-android", "--report", str(self.file)]), 1)
        result = json.loads(self.file.read_bytes())
        self.assertFalse(result["launched"])
        self.assertEqual(result["inspection"], value)
        self.assertNotIn("certificate_sha256", result["inspection"])

    def test_pins_select_only_amd64_inputs_and_reject_replacements(self):
        row = ("deb-libdemo chrome 56 " + "a" * 64
               + " https://deb.debian.org/debian/pool/main/d/demo/demo_1_amd64.deb\n")
        excluded = row.replace("chrome", "unused") + row.replace("_amd64", "_all")
        self.file.write_text(excluded + row)
        self.assertEqual(list(apps.pinned_libraries(self.file)), [(56, "a" * 64, row.split()[-1])])
        for bad in (row + row, row.replace("https:", "http:"), row.replace("/d/demo", "/../demo"),
                    row.replace("a" * 64, "A" * 64), row.replace("56 ", "0 "), excluded):
            self.file.write_text(bad)
            with self.assertRaises(ValueError):
                list(apps.pinned_libraries(self.file))

    def test_image_requires_the_reviewed_package_in_addition_to_the_index(self):
        report = {}
        with patch.object(apps, "download", return_value=dict(sha256="b" * 64, bytes=99)), \
                patch.object(apps, "yandex_entry", return_value=(apps.BASE, 99, "b" * 64)), \
                patch.object(apps, "inspect_deb") as inspect:
            with self.assertRaisesRegex(ValueError, "review this package"):
                apps.inspect("yandex", report, None, self.root, self.root / "yandex_browser.orbimg")
            self.assertTrue(report["index_match"])
            inspect.assert_not_called()

    def test_yandex_private_module_is_bound_to_the_reviewed_file(self):
        plugin = dict(name="widgets/common.so", bytes=9_585_568, mode="0644", kind="regular")
        ignored = dict(plugin, name="widgets/demo.so")

        def select(rows):
            return apps.browser_libraries({"yandex_delivery": {"libraries": rows}})

        self.assertEqual(select([ignored, plugin]), ["widgets/common.so"])
        for entries in ([], [ignored], [plugin, plugin], [dict(plugin, kind="symlink")],
                        [dict(plugin, bytes=1)], [dict(plugin, mode="4644")]):
            with self.assertRaisesRegex(ValueError, "private library"):
                select(entries)

    def test_browser_page_identities_bind_each_exact_member_including_short_last_page(self):
        from test_deb_command import CODE, deb, record
        main, helper = CODE + b"m" * 4121, CODE + b"h" * 135
        root = "opt/yandex/browser/"
        names = {"yandex_browser": len(main), "chrome_crashpad_handler": len(helper)}
        deb(self.file, record(root + "yandex_browser", main, 0o755),
            record(root + "chrome_crashpad_handler", helper, 0o755),
            record("opt/other/chrome_crashpad_handler", helper, 0o755),
            record("opt/other/yandex_browser", main, 0o4755), name="yandex-browser-stable")
        with patch.object(apps, "YANDEX_FILES", names):
            entries = apps.inventory(self.file)["entries"]
        for row, data in zip(entries[:2], [main, helper], strict=True):
            pages = [hashlib.sha256(data[i:i+4096]).digest() for i in range(0, len(data), 4096)]
            self.assertEqual(row["sha256"], hashlib.sha256(data).hexdigest())
            self.assertEqual(row["page_table_sha256"], hashlib.sha256(b"".join(pages)).hexdigest())
            self.assertEqual(row["pages"], len(pages))
        for row in entries[2:] + apps.inventory(self.file)["entries"]:
            self.assertNotIn("page_table_sha256", row)

    def test_inspection_selects_crash_handler_only_for_the_verified_archive(self):
        self.file.write_bytes(b"local input")
        entries = [dict(path="/opt/yandex/browser/" + name, bytes=size, format="x86-64", privileged=False)
                   for name, size in apps.YANDEX_FILES.items()]
        catalog = dict(candidates=2, entries=entries)
        with patch.object(apps, "inventory", return_value=catalog), patch.object(apps.deb, "run") as run:
            apps.inspect_deb(self.file, "yandex-browser-stable")
            self.assertEqual(run.call_args.args[0].helper, [])
            with patch.object(apps, "YANDEX_SHA256", apps.deb.digest(self.file)):
                result = apps.inspect_deb(self.file, "yandex-browser-stable")
            self.assertEqual(result["scope"], "browser_and_crash_handler")
            self.assertEqual(run.call_args.args[0].helper, ["chrome_crashpad_handler"])
            self.assertIsNone(run.call_args.args[0].output)

    def test_yandex_handler_is_bound_to_the_reviewed_regular_executable(self):
        helper = dict(path="/opt/yandex/browser/chrome_crashpad_handler", bytes=1724304,
                      format="x86-64", privileged=False)
        other = dict(helper, path="/opt/yandex/browser/yandex_browser-sandbox", privileged=True)
        self.assertEqual(apps.browser_helpers(dict(entries=[helper, other])), ["chrome_crashpad_handler"])
        for bad in ([], [other], [dict(helper, format="link")], [dict(helper, bytes=1724305)],
                    [dict(helper, privileged=True)], [dict(helper, format="script")], [helper, helper]):
            with self.assertRaises(ValueError):
                apps.browser_helpers(dict(entries=bad))

    def test_resources_stay_under_the_pinned_browser_and_exclude_links_and_code(self):
        def scan(path, accept):
            for name, mode in (("opt/yandex/browser/icudtl.dat", 0o644),
                               ("opt/yandex/browser/locales/en-US.pak", 0o644),
                               ("opt/yandex/browser/locales/ru.pak", 0o4755),
                               ("opt/yandex/browser/resources.pak", 0o755),
                               ("opt/yandex/browser/custom.pak", 0o644),
                               ("opt/yandex/browser/yandex_100_percent.pak", 0o644),
                               ("opt/yandex/browser/browser_200_percent.pak", 0o644),
                               ("opt/yandex/browser/private/code.pak", 0o644),
                               ("other/opt/yandex/browser/chrome_100_percent.pak", 0o644)):
                item = tarfile.TarInfo(name)
                item.mode, item.size = mode, 1
                accept(apps.deb.relative(name), item, None)
            item = tarfile.TarInfo("opt/yandex/browser/snapshot_blob.bin")
            item.type, item.linkname = tarfile.SYMTYPE, "/external/data"
            accept(apps.deb.relative(item.name), item, None)

        with patch.object(apps.deb, "archive_members", scan):
            catalog = apps.inventory("ignored")
            rows = catalog["yandex_data"]
            self.assertEqual(catalog["other_packs"], [{"name": "custom.pak", "bytes": 1}])
        self.assertEqual(rows, [{"name": "icudtl.dat", "bytes": 1},
                                {"name": "locales/en-US.pak", "bytes": 1},
                                {"name": "yandex_100_percent.pak", "bytes": 1},
                                {"name": "browser_200_percent.pak", "bytes": 1}])

        def twice(path, accept):
            scan(path, accept)
            scan(path, accept)

        with patch.object(apps.deb, "archive_members", twice), self.assertRaises(ValueError):
            apps.inventory("ignored")

    def test_inventory_never_follows_links_and_reports_real_archive_paths(self):
        archive = self.root / "data.tar"
        code = b"\x7fELF\x02\x01\x01" + bytes(9) + b"\x03\0\x3e\0"
        with tarfile.open(archive, "w") as out:
            link = tarfile.TarInfo("usr/bin/discord")
            link.type, link.linkname = tarfile.SYMTYPE, "/external/discord"
            out.addfile(link)
            for mode, name, body in [(0o755, "discord", code), (0o4755, "Discord", code),
                                     (0o755, "lib.so.1", code), (0o644, "asset", code),
                                     (0o755, "start", b"#!/bin/sh\n")]:
                item = tarfile.TarInfo("./usr/share/discord/" + name)
                item.mode, item.size = mode, len(body)
                out.addfile(item, io.BytesIO(body))

        def scan(path, accept):
            with tarfile.open(path, mode="r|") as stream:
                for item in stream:
                    accept(apps.deb.relative(item.name.removeprefix("./")), item, stream)

        with patch.object(apps.deb, "archive_members", scan):
            result = apps.inventory(archive)
        self.assertEqual(result["links"], 1)
        self.assertEqual(result["regular"], 5)
        self.assertEqual(result["candidates"], 3)
        self.assertEqual(apps.unique_program(result, "discord"), "/usr/share/discord/discord")
        self.assertIsNone(apps.unique_program(result, "steam-launcher"))
        result["entries"][2]["privileged"] = False
        self.assertIsNone(apps.unique_program(result, "discord"))
        result["entries"][1]["path"] = "/usr/share/discord/another-app"
        result["candidates"] = 100
        self.assertIsNone(apps.unique_program(result, "discord"))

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
