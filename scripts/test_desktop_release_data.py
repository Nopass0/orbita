"""Exercise data delivery from a pinned Debian package without executing its contents."""
import hashlib
import io
import runpy
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import desktop_release as release


class DataMembers(unittest.TestCase):
    def test_approved_sizes_and_sorting(self):
        self.assertEqual(release.DATA["discord"], {"launcher.conf": 60})
        self.assertEqual(len(release.DATA["yandex"]), 6)
        self.assertLessEqual(set(release.DATA["yandex"]), release.upstream.YANDEX_DATA)
        self.assertEqual(sum(release.DATA["yandex"].values()), 46_924_632)
        self.assertNotIn("browser_200_percent.pak", release.DATA["yandex"])

    def make(self, root, *, count=1, kind=tarfile.REGTYPE, mode=0o644, sparse=False,
             size=60, content=b"d"*60, approved=True):
        source = b"verified"
        digest = hashlib.sha256(source).hexdigest() if approved else "0"*64
        prog = b"test"
        spec = (digest, len(source), "/usr/share/discord/discord", len(prog))

        def fetch(url, hosts, path, expected):
            path.write_bytes(source)

        def archive(package, visit):
            self.assertTrue(approved)
            def member(name, body, perms, entry_type, length, holes):
                item = tarfile.TarInfo(name)
                item.size, item.mode, item.type = length, perms, entry_type
                if holes:
                    item.sparse = [(0, length)]
                with patch.object(tarfile.TarFile, "extractfile", return_value=io.BytesIO(body)):
                    visit(Path(name), item, tarfile.TarFile)
            member("elsewhere/launcher.conf", b"a"*60, 0o644, tarfile.REGTYPE, 60, False)
            member("usr/share/discord/discord", prog, 0o755, tarfile.REGTYPE, 4, False)
            # A helper is another program and never a data resource.
            member("usr/share/discord/updater_bootstrap", prog, 0o755, tarfile.REGTYPE, 4, False)
            for _ in range(count):
                member("usr/share/discord/launcher.conf", content, mode, kind, size, sparse)
        with patch.object(release.upstream, "download", fetch), \
                patch.object(release.upstream, "discord_release"), \
                patch.object(release.deb, "archive_members", archive), \
                patch.dict(release.PROGRAMS, discord=spec):
            return release.download("discord", root, resources=True)

    def test_associations_match_owner_and_original_bytes(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            program = self.make(root)
            self.assertEqual(program.read_bytes(), b"test")
            self.assertEqual(sorted(p.name for p in root.iterdir()), ["discord", "discord.files"])
            ((owner, path, source),) = release.resources_for("discord", program)
            self.assertEqual((owner, path, source.read_bytes()), ("discord", "launcher.conf", b"d"*60))
            with self.assertRaises(ValueError):
                release.resources_for("yandex", program)
            source.write_bytes(b"short")
            with self.assertRaises(ValueError):
                release.resources_for("discord", program)

    def test_missing_malformed_or_unpinned_data_prevents_launch(self):
        for kwargs in (dict(count=0), dict(count=2), dict(kind=tarfile.SYMTYPE),
                       dict(kind=tarfile.LNKTYPE), dict(kind=tarfile.DIRTYPE), dict(mode=0o755),
                       dict(mode=0o4644), dict(mode=0o2644), dict(sparse=True), dict(approved=False),
                       dict(size=1), dict(content=b"short"), dict(content=b"x"*61)):
            with self.subTest(kwargs=kwargs), tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                with self.assertRaises(ValueError):
                    self.make(root, **kwargs)
                self.assertFalse(list(root.iterdir()))

    def test_media_must_have_exactly_the_requested_files(self):
        verify = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-release.py")))["verify_inputs"]
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            program = self.make(root)
            members = release.resources_for("discord", program)
            entry = "/programs/discord"
            data = entry + ".files/launcher.conf"
            with patch.dict(release.PROGRAMS, discord=("", 0, "/usr/share/discord/discord", 4)):
                base = {entry: (4, release.deb.digest(program))}
                pins = {**base, data: (60, release.deb.digest(members[0][2]))}
                verify(base, "discord", program, [])
                verify(pins, "discord", program, members)
                for bad, selection in ((pins, []), (base, members), ({**pins, data: (60, "0"*64)}, members),
                                       ({**pins, "/programs/unrelated": (4, "")}, members),
                                       (pins, members*2), (pins, [("unrelated", *members[0][1:])])):
                    with self.assertRaises(ValueError):
                        verify(bad, "discord", program, selection)

    def test_existing_data_directory_or_link_is_not_reused(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "discord.files").symlink_to(root, target_is_directory=True)
            with self.assertRaises(FileExistsError):
                self.make(root)
            self.assertFalse((root / "discord").exists())
            self.assertFalse((root / "data-0").exists())


if __name__ == "__main__":
    unittest.main()
