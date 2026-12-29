import hashlib
import io
from pathlib import Path
import runpy
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import desktop_release as release


TRIAL = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-release.py")))
LOAD = "desktop: load wayland pid=2 mapping+image=17ms sdk_pages=0\n"
WINDOW = "desktop: native window opened wayland pid=2 mount_ms=23\n"
EXIT = "desktop job wayland exit=1 slices=8 pid=2 ap_ticks=0 ap_calls=0\n"


class VendorProgram(unittest.TestCase):
    def test_only_selected_ordinary_executable_may_be_copied(self):
        def copy(mode=0o755, kind=tarfile.REGTYPE, data=b"main", count=1, sparse=False):
            def archive(_, accept):
                for _ in range(count):
                    member = tarfile.TarInfo("program")
                    member.type, member.mode, member.size = kind, mode, 4
                    member.sparse = [(0, 4)] if sparse else None
                    with patch.object(tarfile.TarFile, "extractfile", return_value=io.BytesIO(data)):
                        accept(Path("program"), member, tarfile.TarFile)
            result = io.BytesIO()
            with patch.object(release.deb, "archive_members", archive):
                release.copy_member(None, "/program", 4, result)
            return result.getvalue()
        self.assertEqual(copy(), b"main")
        for row in (dict(mode=0o644), dict(mode=0o2755), dict(mode=0o4755), dict(sparse=True),
                    dict(kind=tarfile.SYMTYPE), dict(kind=tarfile.LNKTYPE), dict(data=b"short"),
                    dict(data=b""), dict(count=2), dict(count=0)):
            with self.subTest(case=row), self.assertRaises(ValueError):
                copy(**row)

    def test_release_digest_is_checked_before_parsing_and_output_cannot_replace_a_link(self):
        body = b"four"
        entry = "/usr/share/discord/discord"
        def downloaded(url, hosts, path, size):
            path.write_bytes(body)
        with tempfile.TemporaryDirectory() as folder, \
                patch.object(release.upstream, "download", downloaded), \
                patch.object(release.upstream, "discord_release") as reviewed, \
                patch.object(release, "copy_member") as copy:
            root = Path(folder)
            with patch.dict(release.PROGRAMS, discord=("0"*64, 4, entry, 4)):
                with self.assertRaises(ValueError):
                    release.download("discord", root)
            reviewed.assert_not_called()
            copy.assert_not_called()
            target = root / "existing"
            target.write_bytes(b"keep")
            (root / "discord").symlink_to(target)
            with patch.dict(release.PROGRAMS, discord=(hashlib.sha256(body).hexdigest(), 4, entry, 4)):
                with self.assertRaises(FileExistsError):
                    release.download("discord", root)
            self.assertEqual(target.read_bytes(), b"keep")

    def test_runtime_does_not_publish_an_unverified_module(self):
        with tempfile.TemporaryDirectory() as folder, \
                patch.dict(release.EXTRA, contents=lambda *args: None, member=lambda *args: None,
                           convert=lambda *args: b"bad"):
            output = Path(folder) / "extra"
            with self.assertRaisesRegex(ValueError, "unreviewed system module"):
                release.runtime(None, None, output)
            self.assertFalse(output.exists())


class Lifecycle(unittest.TestCase):
    def test_movie_uses_observed_intervals_and_only_known_frame_names(self):
        timeline = TRIAL["timeline"]
        self.assertEqual(timeline([350_000_000, 610_000_000]).splitlines(), [
            "ffconcat version 1.0", "file release-selected.ppm", "duration 0.350000000",
            "file release-00.ppm", "duration 0.260000000", "file release-01.ppm"])
        for frames in ([], [0], [2, 1], [1, 1], [True], list(range(1, 62))):
            with self.assertRaises(ValueError):
                timeline(frames)

    def test_exit_or_job_receipt_alone_is_not_a_window(self):
        observe = TRIAL["observe"]
        status = TRIAL["status"]
        for log, samples, expected in (
                ("", [], "not_admitted"), (LOAD, [], "no_window"), (LOAD + EXIT, [], "exited"),
                (LOAD + WINDOW, [.2], "unconfirmed_frame"),
                (LOAD + WINDOW, [.2, .01], "unconfirmed_frame"),
                (LOAD + WINDOW, [.2, .2], "window_candidate"),
                (LOAD + WINDOW + EXIT, [.2, .2], "exited")):
            self.assertEqual(status(observe("boot", "boot"+log), samples), expected)
        self.assertEqual(observe("", LOAD+WINDOW[:-1]), dict(mapping_ms=17, pid=2))
        self.assertNotIn("private", str(observe("", LOAD+"private\n"+WINDOW)))
        self.assertEqual(observe("", LOAD+EXIT)["exit"], 1)

    def test_reject_replays_foreign_owners_and_other_launch_paths(self):
        for row in (LOAD+LOAD, WINDOW, LOAD+EXIT+WINDOW, LOAD+WINDOW+WINDOW,
                    LOAD+WINDOW.replace("pid=2", "pid=1"), LOAD+EXIT.replace("pid=2", "pid=1"),
                    LOAD.replace("sdk_pages=0", "sdk_pages=1"), "desktop: load telegram\n",
                    "desktop: load elf \n", "PANIC:\n", "desktop: builtin terminal\n"):
            with self.subTest(row=row), self.assertRaises(ValueError):
                TRIAL["observe"]("", row)
        with self.assertRaises(ValueError):
            TRIAL["observe"]("first", "second")


if __name__ == "__main__":
    unittest.main()
