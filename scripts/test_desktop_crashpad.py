"""Inert package contents for the opt-in Yandex browser and Crashpad launch."""
from contextlib import ExitStack
from dataclasses import replace
import hashlib
import io
from pathlib import Path
import runpy
import shutil
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import desktop_release as release
import desktop_tool as private


TRIAL = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-release.py")))
USB = TRIAL["BUILD"]


def pin(data):
    return len(data), hashlib.sha256(data).hexdigest()


def pages(data):
    return b"".join(hashlib.sha256(data[i:i+4096]).digest() for i in range(0, len(data), 4096))


class BrowserPair(unittest.TestCase):
    def setUp(self):
        stack = ExitStack()
        self.addCleanup(stack.close)
        self.folder = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        self.loader = self.folder / "loader.efi"
        self.loader.write_bytes(b"EFI")
        self.first, self.second = b"parent" * 2020, b"crash" * 1007
        self.package = b"test deb"
        self.entry = release.PROGRAMS["yandex"][2]
        current = private.BROWSER
        self.pair = replace(current, parent_pin=pin(self.first), tool_pin=pin(self.second),
                            table_pin=pin(pages(self.second)),
                            owner_table=(current.owner_table[0], pin(pages(self.first))))
        spec = (pin(self.package)[1], len(self.package), self.entry, len(self.first))
        stack.enter_context(patch.dict(release.PROGRAMS, yandex=spec))
        stack.enter_context(patch.dict(release.DATA, yandex={"resources.pak": 42}))
        stack.enter_context(patch.object(private, "BROWSER", self.pair))
        stack.enter_context(patch.object(release.upstream, "download",
                            lambda url, hosts, path, expected: path.write_bytes(self.package)))
        stack.enter_context(patch.object(release.upstream, "yandex_entry",
                            return_value=("pinned", len(self.package), pin(self.package)[1])))
        stack.enter_context(patch.object(release.deb, "control", return_value={
            "Package": release.upstream.OFFICIAL["yandex"][2], "Architecture": "amd64",
        }))
        self.scan = stack.enter_context(patch.object(release.deb, "archive_members", side_effect=self.archive))
        self.mode, self.count, self.kind = 0o755, 1, tarfile.REGTYPE
        self.widget = b"private library" * 371
        self.widget_mode, self.widget_count, self.widget_kind = 0o644, 1, tarfile.REGTYPE
        stack.enter_context(patch.object(private, "WIDGET_PIN", pin(self.widget)))

    def archive(self, _, visit):
        def item(name, data, mode=0o755, kind=tarfile.REGTYPE):
            member = tarfile.TarInfo(name)
            member.size, member.type, member.mode = len(data), kind, mode
            with patch.object(tarfile.TarFile, "extractfile", return_value=io.BytesIO(data)):
                visit(Path(name), member, tarfile.TarFile)
        root = "opt/yandex/browser/"
        item("elsewhere/" + self.pair.name, self.second)
        for _ in range(self.count):
            item(root + self.pair.name, self.second, self.mode, self.kind)
        item(root + "resources.pak", b"!" * 42, 0o644)
        item(root + self.pair.owner, self.first)
        item("elsewhere/widgets/common.so", self.widget, 0o644)
        for _ in range(self.widget_count):
            item(root + "widgets/common.so", self.widget, self.widget_mode, self.widget_kind)

    def stage(self, *, widget=False):
        program = release.download("yandex", self.folder, resources=True, crashpad=True, widget=widget)
        return program, release.resources_for("yandex", program), release.tools_for("yandex", program)

    def test_one_pass_tables_cover_last_pages_and_never_reach_media(self):
        program, data, tools = self.stage()
        self.scan.assert_called_once()
        self.assertEqual((self.folder / "crashpad.pages").read_bytes(), pages(self.second))
        self.assertEqual((self.folder / "browser.pages").read_bytes(), pages(self.first))
        entries, locks = USB["plan"](self.loader, None, None, [program], resources=data, tools=tools)
        self.assertEqual({path: source.read_bytes() for source, path in entries}, {
            "/programs/yandex_browser": self.first,
            "/programs/yandex_browser.files/resources.pak": b"!" * 42,
            "/programs/yandex_browser.tools/chrome_crashpad_handler": self.second,
        })
        TRIAL["verify_inputs"](locks, "yandex", program, data, tools)
        for bad in [[], [(private.PARENT, private.NAME, tools[0][2])],
                    [(program.name, private.NAME, tools[0][2])], tools * 2]:
            with self.assertRaises(ValueError):
                TRIAL["verify_inputs"](locks, "yandex", program, data, bad)
        with self.assertRaises(ValueError):
            release.tools_for("discord", program)
        for file in (program, tools[0][2]):
            body = file.read_bytes()
            file.write_bytes(body[:-1] + b"?")
            with self.assertRaises(ValueError):
                USB["plan"](self.loader, None, None, [program], resources=data, tools=tools)
            file.write_bytes(body)

    def test_other_roles_and_hidden_alias_cannot_grant_a_launch(self):
        for app, data, tools in (("yandex", False, False), ("discord", True, False), ("yandex", True, True)):
            with self.assertRaises(ValueError):
                release.download(app, self.folder, resources=data, tools=tools, crashpad=True)
        program, _, tools = self.stage()
        actual = tools[0][2]
        target = actual.rename(self.folder / "other")
        actual.symlink_to(target)
        with self.assertRaises(ValueError):
            release.tools_for("yandex", program)

    def test_invalid_pair_never_publishes_owner(self):
        for attr, value in [("count", 0), ("count", 2), ("mode", 0o644), ("mode", 0o4755),
                            ("kind", tarfile.SYMTYPE), ("kind", tarfile.LNKTYPE),
                            ("first", self.first[:-1] + b"!"), ("second", self.second[:-1] + b"!")]:
            with self.subTest(field=attr), patch.object(self, attr, value):
                with self.assertRaises(ValueError):
                    self.stage()
                self.assertEqual(list(self.folder.iterdir()), [self.loader])
        for pair in (replace(self.pair, table_pin=pin(b"!")),
                     replace(self.pair, owner_table=("browser.pages", pin(b"!")))):
            with patch.object(private, "BROWSER", pair):
                with self.assertRaises(ValueError):
                    self.stage()
                self.assertEqual(list(self.folder.iterdir()), [self.loader])

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mdir", "mmd", "mkfs.fat")),
                         "requires FAT utilities")
    def test_long_browser_and_handler_names_round_trip_on_fat32(self):
        sample = runpy.run_path(str(Path(__file__).with_name("test_make_live_usb.py")))["sample_efi"]
        self.loader.write_bytes(sample() + b"usb: protected BOT capacity=")
        program, data, tools = self.stage()
        disk = self.folder / "desktop.img"
        result = USB["build"](disk, self.loader, None, None, [program],
                              compact_fat=True, resources=data, tools=tools)
        pins = {path: (row["bytes"], row["sha256"]) for path, row in result["files"].items()}
        self.assertEqual(len(pins), 4)
        TRIAL["verify_inputs"](pins, "yandex", program, data, tools)
        key = "/programs/yandex_browser.tools/chrome_crashpad_handler"
        self.assertEqual(USB["readback"](disk, key), pin(self.second))

    def test_widget_requires_the_exact_private_library_without_relaxing_data_checks(self):
        with self.assertRaises(ValueError):
            release.download("yandex", self.folder, resources=True, widget=True)
        for field, value in [("widget_count", 0), ("widget_count", 2), ("widget_mode", 0o755),
                             ("widget_mode", 0o4644), ("widget_kind", tarfile.SYMTYPE),
                             ("widget_kind", tarfile.LNKTYPE), ("widget", self.widget[:-1]),
                             ("widget", self.widget[:-1] + b"?")]:
            with self.subTest(field=field), patch.object(self, field, value):
                with self.assertRaises(ValueError):
                    self.stage(widget=True)
                self.assertEqual(list(self.folder.iterdir()), [self.loader])
        program, data, tools = self.stage(widget=True)
        module = tools[0][2].with_name(private.WIDGET)
        self.assertEqual(module.read_bytes(), self.widget)
        entries, pins = USB["plan"](self.loader, None, None, [program], resources=data, tools=tools, widget=module)
        self.assertIn((module, private.WIDGET_PATH), entries)
        TRIAL["verify_inputs"](pins, "yandex", program, data, tools, widget=module)
        with self.assertRaises(ValueError):
            TRIAL["verify_inputs"](pins, "yandex", program, data, tools)
        with self.assertRaises(ValueError):
            USB["resource_files"]([program], [(program.name, "widgets/common.so", module)])
        for libraries, source in [([], module), (tools, tools[0][2]), (tools, self.folder / private.WIDGET)]:
            with self.assertRaises(ValueError):
                USB["plan"](self.loader, None, None, [program], resources=data, tools=libraries, widget=source)
        module.write_bytes(self.widget[:-1] + b"?")
        with self.assertRaises(ValueError):
            USB["plan"](self.loader, None, None, [program], resources=data, tools=tools, widget=module)
        module.unlink()
        module.symlink_to(tools[0][2])
        with self.assertRaises(ValueError):
            private.widget_binding([program], tools, module)

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mdir", "mmd", "mkfs.fat")),
                         "requires FAT utilities")
    def test_widget_uses_the_larger_verified_layout_and_the_original_module_bytes(self):
        sample = runpy.run_path(str(Path(__file__).with_name("test_make_live_usb.py")))["sample_efi"]
        self.loader.write_bytes(sample() + b"usb: protected BOT capacity=")
        program, data, tools = self.stage(widget=True)
        disk = self.folder / "desktop.img"
        module = tools[0][2].with_name(private.WIDGET)
        result = USB["build"](disk, self.loader, None, None, [program],
                              resources=data, tools=tools, widget=module)
        self.assertEqual(result["fat32"]["sectors"], 480 * 2048)
        self.assertEqual(USB["readback"](disk, private.WIDGET_PATH), pin(self.widget))
        self.assertEqual(USB["readback"](disk, "/programs/yandex_browser"), pin(self.first))
