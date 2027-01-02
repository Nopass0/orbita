"""Linux control contracts. No network, vendor application or VM is needed."""
import base64
import hashlib
import io
import json
import os
from pathlib import Path
import socket
import struct
import tarfile
import tempfile
import unittest
from unittest.mock import patch

from PIL import Image

from discord_linux import guest, image, run


def receipt(*, frame=None, **fields):
    raw = dict(jitless=False, open_ms={"program": 2}, present_ms={}, window_ms=None,
               frame_ms=None, observed_ms=45008, exit_code=None)
    raw.update(fields)
    png = io.BytesIO()
    if frame:
        frame.save(png, format="PNG")
    return b"LINUX1 " + base64.b64encode(json.dumps(raw).encode()) + b" " + base64.b64encode(png.getvalue()) + b"\n"


class Observation(unittest.TestCase):
    def test_inotify_uses_real_opens_and_ignores_unrelated_files(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name in guest.WATCH.values():
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).touch()
            watcher = guest.Opens(root)
            try:
                seen = {}
                (root / "unrelated").touch()
                (root / "updater.node").stat()
                (root / "resources/app.asar").read_bytes()
                watcher.read(seen, 7)
                self.assertEqual(seen, {"app_archive": 7})
                (root / "resources/app.asar").read_bytes()
                (root / "updater.node").read_bytes()
                watcher.read(seen, 11)
                self.assertEqual(seen, {"app_archive": 7, "updater_addon": 11})
            finally:
                watcher.close()

    def test_private_profile_observes_only_lock_shape_without_following_links(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            fd = os.open(root, os.O_DIRECTORY)
            try:
                result = {}
                guest.profile(fd, result, 0)
                self.assertEqual(result, {})
                profile = root / ".config/Discord"
                profile.mkdir(parents=True)
                (profile / "SingletonLock").touch()
                (profile / "1.0.177").symlink_to(root)
                (root / "modules").mkdir()
                guest.profile(fd, result, 3)
                self.assertEqual(result, dict(configuration=3, profile=3))
                (profile / "SingletonLock").unlink()
                (profile / "SingletonLock").symlink_to("never-read")
                with patch.object(os, "readlink", side_effect=AssertionError()):
                    guest.profile(fd, result, 4)
                self.assertEqual(result, dict(configuration=3, profile=3, singleton_lock=4))
            finally:
                os.close(fd)

    def test_only_visible_native_window_of_the_correct_linux_executable(self):
        node = dict(visible=True, shell="xdg_shell", pid=os.getpid(), name="unused",
                    rect=dict(x=8, y=3, width=512, height=400))
        a, b = socket.socketpair()
        with a, b, patch.object(guest, "PROGRAM", Path("/proc/self/exe")):
            items = [node, dict(node, visible=False), dict(node, shell="xwayland"),
                     dict(node, pid=1), dict(node, pid=2147483647)]
            data = json.dumps({"nodes": [{"floating_nodes": items}]}).encode()
            b.sendall(struct.pack("<6sII", b"i3-ipc", len(data), 4) + data)
            self.assertEqual(list(guest.rectangles(guest.tree(a))), [(8, 3, 512, 400)])
            self.assertEqual(b.recv(14), struct.pack("<6sII", b"i3-ipc", 0, 4))
        self.assertEqual(list(guest.rectangles(node)), [])

    def test_publication_discards_unknown_fields_and_impossible_results(self):
        for fields in (dict(path="unused"), dict(open_ms={"other": 1}),
                       dict(open_ms={"program": True}), dict(present_ms={"singleton_lock": 0}),
                       dict(present_ms={"configuration": 50000}), dict(open_ms={}),
                       dict(window_ms=45001), dict(frame_ms=15), dict(exit_code="unused"),
                       dict(jitless=True)):
            with self.assertRaises(ValueError):
                run.checked(receipt(**fields), "default")
        for raw in (receipt() * 2, b"prefix " + receipt(), receipt() + b"after"):
            with self.assertRaises(ValueError):
                run.checked(raw, "default")
        self.assertEqual(run.checked(receipt(), "default")[1], None)

    def test_window_and_nonuniform_pixels_are_separate_observations(self):
        self.assertEqual(run.checked(receipt(window_ms=10), "default")[1], None)
        sample = Image.frombytes("RGB", (16, 16), bytes(range(256)) * 3)
        raw = receipt(window_ms=10, frame_ms=30, frame=sample)
        _, data = run.checked(raw, "default")
        self.assertEqual(Image.open(io.BytesIO(data)).tobytes(), sample.tobytes())
        for frame in (Image.new("RGB", (16, 16)), Image.new("RGB", (801, 20))):
            with self.assertRaises(ValueError):
                run.checked(receipt(window_ms=10, frame_ms=30, frame=frame), "default")
        with self.assertRaises(ValueError):
            run.checked(receipt(window_ms=10, frame_ms=9, frame=sample), "default")

    def test_two_boot_modes_never_share_a_disk_or_a_network_card(self):
        for mode in run.MODES + run.FILES:
            for accel in ("kvm", "tcg"):
                args = run.command(Path("base"), "ram", mode, accel)
                self.assertEqual(args[args.index("-nic") + 1], "none")
                self.assertIn("-nodefaults", args)
                self.assertTrue(args[-1].endswith(str(int(mode != "default"))))
                for option in ("-net", "-netdev", "-drive", "-device", "-fsdev", "-virtfs"):
                    self.assertNotIn(option, args)

    def test_file_pair_only_differs_in_crash_reporter_and_always_keeps_sandbox(self):
        complete = dict(image.PINS)
        first, second = (image.selected(complete, mode) for mode in run.FILES)
        self.assertEqual(second.keys() ^ first.keys(), {"chrome_crashpad_handler"})
        self.assertNotIn("chrome_crashpad_handler", first)
        self.assertIn("chrome-sandbox", first)
        self.assertIn("updater.node", first)
        for mode, group in zip(run.FILES, (first, second), strict=True):
            self.assertEqual({k for k, name in guest.WATCH.items() if name not in group},
                             set(guest.OMIT[mode]))
            self.assertIn("reference_layout=" + mode, run.command(Path("base"), "ram", mode, "tcg")[-1])
        del complete["chrome-sandbox"]
        with self.assertRaises(ValueError):
            image.selected(complete, "files")

    def test_missing_or_inconsistent_file_comparison_is_not_accepted(self):
        base = dict(jitless=True, layout="files")
        self.assertTrue(run.checked(receipt(**base), "files")[0]["jitless"])
        with self.assertRaises(ValueError):
            run.checked(receipt(**base), "files_crashpad")
        with self.assertRaises(ValueError):
            run.checked(receipt(**base, open_ms={"program": 1, "crash_reporter": 9}), "files")
        with self.assertRaises(ValueError):
            run.checked(receipt(**base), "jitless")


class Packaging(unittest.TestCase):
    def setUp(self):
        self.files = {"Discord": b"test owner", "chrome-sandbox": b"test sandbox",
                      "resources/app.asar": b"test resource"}
        def digest(data):
            return hashlib.sha256(data).hexdigest()

        self.pins = {k: (len(data), digest(data)) for k, data in self.files.items()}
        table = digest(bytes.fromhex(digest(self.files["Discord"])))
        self.enterContext(patch.multiple(image, PINS=self.pins, TABLES={"Discord": table},
                                         INVENTORY=dict(regular=3, directories=0, links=0,
                                                        bytes=sum(map(len, self.files.values())))))

    def package(self):
        raw = io.BytesIO()
        with tarfile.open(mode="w", fileobj=raw) as archive:
            for name, data in self.files.items():
                info = tarfile.TarInfo("vendor/" + name)
                info.mode = 0o6755
                info.size = len(data)
                archive.addfile(info, io.BytesIO(data))
        raw.seek(0)
        return raw

    def test_newc_keeps_bytes_and_one_authenticated_guest_sandbox_mode(self):
        out = io.BytesIO()
        image.append(self.package(), out)
        out.seek(0)
        result = {}
        while True:
            self.assertEqual(out.read(6), b"070701")
            row = [int(out.read(8), 16) for _ in range(13)]
            name = out.read(row[11])[:-1].decode("ascii")
            out.read(-out.tell() % 4)
            if name == "TRAILER!!!":
                break
            self.assertEqual(row[2:4], [0, 0])
            result[name] = (row[1], out.read(row[6]))
            out.read(-out.tell() % 4)
        self.assertEqual(result["opt/Discord/Discord"], (0o100555, self.files["Discord"]))
        self.assertEqual(result["opt/Discord/chrome-sandbox"], (0o104755, self.files["chrome-sandbox"]))
        self.assertEqual(result["opt/Discord/resources/app.asar"], (0o100444, self.files["resources/app.asar"]))

    def test_other_owner_helper_or_page_table_aborts_before_writing(self):
        for key in self.files:
            with patch.dict(self.files, {key: bytes(len(self.files[key]))}):
                out = io.BytesIO()
                with self.assertRaises(ValueError):
                    image.append(self.package(), out)
                self.assertEqual(out.tell(), 0)
        with patch.dict(image.TABLES, {"Discord": "0" * 64}), self.assertRaises(ValueError):
            image.validated(self.package())

    def test_distribution_index_is_not_installed_and_other_siblings_are_rejected(self):
        for leaf in ("delta_manifest.json", "not-reviewed"):
            raw = io.BytesIO()
            with tarfile.open(mode="w", fileobj=raw) as archive:
                for name, data in self.files.items():
                    info = tarfile.TarInfo("files/" + name)
                    info.mode, info.size = 0o755, len(data)
                    archive.addfile(info, io.BytesIO(data))
                archive.addfile(tarfile.TarInfo(leaf))
            raw.seek(0)
            with patch.dict(image.INVENTORY, regular=4):
                if leaf == "delta_manifest.json":
                    self.assertEqual(image.validated(raw).keys(), self.files.keys())
                else:
                    with self.assertRaises(ValueError):
                        image.validated(raw)

    def test_unrelated_wrapper_or_name_cannot_become_a_path(self):
        for bad in ("../Discord", "directory/Discord", "other"):
            self.files[bad] = self.files.pop("Discord")
            with self.assertRaises(ValueError):
                image.validated(self.package())
            self.files["Discord"] = self.files.pop(bad)
