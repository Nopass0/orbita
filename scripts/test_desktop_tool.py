"""Synthetic, inert DEB members. The release workflow repeats the checks with the pinned original."""
from contextlib import ExitStack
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


class PrivateTool(unittest.TestCase):
    def setUp(self):
        stack = ExitStack()
        self.addCleanup(stack.close)
        self.folder = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        self.loader = self.folder / "loader.efi"
        self.loader.write_bytes(b"EFI")
        self.first = b"launcher" * 600
        self.second = b"child" * 2000
        self.conf = b"x" * 60
        self.table = b"".join(hashlib.sha256(self.second[i:i+4096]).digest()
                              for i in range(0, len(self.second), 4096))
        self.mode, self.kind, self.count, self.sparse = 0o755, tarfile.REGTYPE, 1, False
        package = b"reviewed"
        spec = (pin(package)[1], len(package), release.upstream.DISCORD_PROGRAM, len(self.first))
        stack.enter_context(patch.dict(release.PROGRAMS, discord=spec))
        stack.enter_context(patch.multiple(private, PARENT_PIN=pin(self.first),
                                           TOOL_PIN=pin(self.second), TABLE_PIN=pin(self.table)))
        stack.enter_context(patch.object(release.upstream, "download",
                                         lambda url, hosts, path, expected: path.write_bytes(package)))
        stack.enter_context(patch.object(release.upstream, "discord_release"))
        stack.enter_context(patch.object(release.deb, "archive_members", self.archive))

    def archive(self, _, visit):
        def item(name, data, mode=0o755, kind=tarfile.REGTYPE, sparse=False):
            member = tarfile.TarInfo(name)
            member.size, member.type, member.mode = len(data), kind, mode
            if sparse:
                member.sparse = [(0, len(data))]
            with patch.object(tarfile.TarFile, "extractfile", return_value=io.BytesIO(data)):
                visit(Path(name), member, tarfile.TarFile)
        root = "usr/share/discord/"
        item(root + "discord", self.first)
        item(root + "launcher.conf", self.conf, 0o644)
        item("elsewhere/updater_bootstrap", self.second)
        for _ in range(self.count):
            item(root + private.NAME, self.second, self.mode, self.kind, self.sparse)

    def stage(self):
        program = release.download("discord", self.folder, resources=True, tools=True)
        return program, release.resources_for("discord", program), release.tools_for("discord", program)

    def plan(self, program, data, tools):
        return USB["plan"](self.loader, None, None, [program], resources=data, tools=tools)

    def test_only_original_bytes_on_fat_and_digests_only_in_the_build_directory(self):
        program, data, tools = self.stage()
        self.assertEqual((self.folder / private.PAGES).read_bytes(), self.table)
        entries, locks = self.plan(program, data, tools)
        self.assertEqual({key: path.read_bytes() for path, key in entries}, {
            "/programs/discord": self.first, "/programs/discord.files/launcher.conf": self.conf,
            "/programs/discord.tools/updater_bootstrap": self.second})
        TRIAL["verify_inputs"](locks, "discord", program, data, tools)
        with self.assertRaises(ValueError):
            TRIAL["verify_inputs"](locks, "discord", program, data)
        locks["/programs/discord.tools/extra"] = pin(self.second)
        with self.assertRaises(ValueError):
            TRIAL["verify_inputs"](locks, "discord", program, data, tools)

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mdir", "mmd", "mkfs.fat")),
                         "requires FAT utilities")
    def test_separate_executable_and_non_executable_directories_round_trip_from_fat32(self):
        sample = runpy.run_path(str(Path(__file__).with_name("test_make_live_usb.py")))["sample_efi"]
        self.loader.write_bytes(sample() + b"usb: protected BOT capacity=")
        program, data, tools = self.stage()
        disk = self.folder / "desktop.img"
        result = USB["build"](disk, self.loader, None, None, [program],
                              compact_fat=True, resources=data, tools=tools)
        pins = {path: (row["bytes"], row["sha256"]) for path, row in result["files"].items()}
        self.assertEqual(len(pins), 4)
        TRIAL["verify_inputs"](pins, "discord", program, data, tools)
        self.assertEqual(USB["readback"](disk, "/programs/discord.tools/updater_bootstrap"), pin(self.second))
        self.assertEqual(USB["readback"](disk, "/programs/discord.files/launcher.conf"), pin(self.conf))

    def test_rejected_download_never_publishes_the_launcher(self):
        for attribute, value in (("kind", tarfile.SYMTYPE), ("mode", 0o644), ("mode", 0o4755),
                                 ("sparse", True), ("count", 0), ("count", 2),
                                 ("second", b"!" + self.second[1:]), ("first", b"!" + self.first[1:])):
            with self.subTest(attribute=attribute, value=str(value)[:15]), patch.object(self, attribute, value):
                with self.assertRaises(ValueError):
                    self.stage()
                self.assertEqual(list(self.folder.iterdir()), [self.loader])
        with patch.object(private, "TABLE_PIN", pin(b"?" + self.table[1:])):
            with self.assertRaises(ValueError):
                self.stage()
        self.assertEqual(list(self.folder.iterdir()), [self.loader])
        for app, resources in (("discord", False), ("yandex", True)):
            with self.assertRaises(ValueError):
                release.download(app, self.folder, resources=resources, tools=True)

    def test_wrong_file_name_owner_count_and_mutation_after_extraction(self):
        program, data, tools = self.stage()
        ((owner, name, child),) = tools
        for wrong in [[("Discord", name, child)], [(owner, "../" + name, child)],
                      tools * 2, [(owner, name, program)], [(owner, name, data[0][2])]]:
            with self.assertRaises(ValueError):
                self.plan(program, data, wrong)
        for path in (program, child):
            content = path.read_bytes()
            path.write_bytes(b"!" + content[1:])
            with self.assertRaises(ValueError):
                self.plan(program, data, tools)
            path.write_bytes(content)
        alias = self.folder / "alias"
        alias.symlink_to(child)
        with self.assertRaises(ValueError):
            self.plan(program, data, [(owner, name, alias)])
