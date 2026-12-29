"""Offline package attribution, without a vendor download or guest startup."""
import io
import json
from pathlib import Path
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import upstream_apps as apps
import yandex_inventory as inventory


class Delivery(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.file = self.root / "release"
        with tarfile.open(self.file, "w") as tar:
            for name in ("sub/libC.so.2", "libB.so", "libA.so", "locales/en-US.pak",
                         "other.bin", "note.txt", "lib.software"):
                item = tarfile.TarInfo("./opt/yandex/browser/" + name)
                if name == "libB.so":
                    item.type, item.linkname = tarfile.SYMTYPE, "/private/never-follow"
                    tar.addfile(item)
                    continue
                item.mode = 0o4755 if name == "libA.so" else 0o644
                item.size = 1
                tar.addfile(item, io.BytesIO(b"x"))
            item = tarfile.TarInfo("usr/lib/libOther.so")
            tar.addfile(item, io.BytesIO())
        self.pin = apps.deb.digest(self.file)

    def scan(self, path, accept):
        with tarfile.open(path, mode="r|") as tar:
            for item in tar:
                accept(apps.deb.relative(item.name.removeprefix("./")), item, tar)

    def report(self):
        with patch.object(apps, "YANDEX_SHA256", self.pin), patch.object(apps.deb, "archive_members", self.scan):
            catalog = apps.inventory(self.file, delivery=True)
        inspection = dict(program=inventory.PROGRAM, inventory=catalog, status="verified_image",
                          requested_helpers=[], requested_resources=["locales/en-US.pak"],
                          package=dict(Package="yandex-browser-stable", sha256=self.pin))
        return dict(app="yandex", index_match=True, download=dict(sha256=self.pin), inspection=inspection)

    def test_inventory_describes_original_members_and_never_follows_an_archive_link(self):
        report = self.report()
        catalog = report["inspection"]["inventory"]
        rows = catalog["yandex_delivery"]
        self.assertEqual([i["name"] for i in rows["libraries"]], ["libA.so", "libB.so", "sub/libC.so.2"])
        self.assertEqual(rows["libraries"][0], dict(name="libA.so", mode="4755", kind="regular", bytes=1))
        self.assertEqual(rows["libraries"][1]["kind"], "symlink")
        self.assertNotIn("private", json.dumps(rows))
        self.assertEqual([i["name"] for i in rows["resources"]], ["locales/en-US.pak", "other.bin"])
        self.assertEqual(catalog["yandex_data"], [dict(name="locales/en-US.pak", bytes=1)])
        self.assertEqual(inventory.probe_index(report, self.pin),
                         "/opt/yandex_browser/yandex_browser:libA.so:libB.so:sub/libC.so.2")
        with patch.object(apps.deb, "archive_members", self.scan):
            self.assertNotIn("yandex_delivery", apps.inventory(self.file))

    def test_pin_is_checked_before_and_after_the_archive_scan(self):
        with patch.object(apps.deb, "archive_members") as scan:
            with self.assertRaises(ValueError):
                apps.inventory(self.file, delivery=True)
            scan.assert_not_called()
        def replace(path, accept):
            self.scan(path, accept)
            path.write_bytes(b"changed")
        with patch.object(apps, "YANDEX_SHA256", self.pin), patch.object(apps.deb, "archive_members", replace):
            with self.assertRaises(ValueError):
                apps.inventory(self.file, delivery=True)

    def test_no_partial_or_ambiguous_index_is_used(self):
        report = self.report()
        image = report["inspection"]
        for replacement in (dict(app="discord"), dict(index_match=False), dict(download={}),
                            dict(inspection=dict(image, package={})),
                            dict(inspection=dict(image, status="blocked")),
                            dict(inspection=dict(image, program=inventory.PROGRAM + "-other"))):
            with self.assertRaises(ValueError):
                inventory.probe_index(dict(report, **replacement), self.pin)
        rows = image["inventory"]["yandex_delivery"]
        for names in (["lib.so", "lib.so"], ["libb.so", "liba.so"], ["../a.so"], ["/a.so"],
                      ["x:lib.so"], ["lib\n.so"], ["lib.software"], ["x" * 256 + ".so"],
                      [None], [f"lib{i:02}.so" for i in range(65)]):
            rows["libraries"] = [dict(name=name) for name in names]
            with self.assertRaises(ValueError):
                inventory.probe_index(report, self.pin)
        rows["libraries"] = []
        self.assertEqual(inventory.probe_index(report, self.pin), inventory.MOUNTED_PROGRAM)

    def test_vendor_identity_and_mounted_executable_are_distinct_and_both_required(self):
        report = self.report()
        image = report["inspection"]
        image.update(requested_helpers=["chrome_crashpad_handler"], requested_resources=[])
        self.assertEqual(inventory.probe_index(report, self.pin).split(":")[0],
                         "/opt/yandex_browser/yandex_browser")
        self.assertEqual(image["program"], "/opt/yandex/browser/yandex_browser")
        for change in (dict(program=inventory.MOUNTED_PROGRAM), dict(requested_helpers=[]),
                       dict(requested_helpers=None), dict(requested_resources=["../x.pak"])):
            with self.assertRaises(ValueError):
                inventory.probe_index(dict(report, inspection=dict(image, **change)), self.pin)

    def test_private_index_is_exclusive_and_requires_verified_output(self):
        args = ["yandex", "--libraries", str(self.root), "--output", str(self.root / "yandex_browser.orbimg"),
                "--probe-index", str(self.root / "index")]
        expected = self.report()
        def inspect(app, report, *unused):
            report["index_match"] = True
            report["download"] = expected["download"]
            return expected["inspection"]
        with patch.object(apps, "YANDEX_SHA256", self.pin), patch.object(apps, "inspect", inspect):
            self.assertEqual(apps.main(args + ["--report", str(self.root / "result")]), 0)
            index = self.root / "index"
            data = index.read_bytes()
            self.assertEqual(data, inventory.probe_index(expected, self.pin).encode("ascii"))
            self.assertEqual(apps.main(args + ["--report", str(self.root / "again")]), 1)
            self.assertEqual(index.read_bytes(), data)

    def test_duplicate_archive_name_stops_the_diagnostic(self):
        delivery = inventory.Delivery()
        key = inventory.DIRECTORY / "libA.so"
        item = tarfile.TarInfo(str(key))
        delivery.observe(key, item)
        with self.assertRaises(ValueError):
            delivery.observe(key, item)
