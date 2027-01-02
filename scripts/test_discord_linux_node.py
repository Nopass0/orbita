"""The offline Node lookup control changes only one read-only resource tree."""
import base64
import gzip
import io
import json
from pathlib import Path
import stat
import sys
import tempfile
import unittest
from unittest.mock import patch

from discord_linux import core, guest, image, run
from test_discord_linux_core import distribution


class NodeControl(unittest.TestCase):
    def records(self, path):
        image_data = io.BytesIO(gzip.decompress(path.read_bytes()))
        files = {}
        while True:
            self.assertEqual(image_data.read(6), b"070701")
            row = [int(image_data.read(8), 16) for _ in range(13)]
            name = image_data.read(row[11])[:-1].decode("ascii")
            image_data.read(-image_data.tell() % 4)
            if name == "TRAILER!!!":
                self.assertEqual(image_data.read(), b"")
                return files
            self.assertNotIn(name, files)
            files[name] = (*row[1:4], image_data.read(row[6]))
            image_data.read(-image_data.tell() % 4)

    def test_two_layouts_share_verified_modules_and_preserve_all_existing_bytes_and_modes(self):
        modules = core.members(distribution(reviewed=True))

        def unpack(_, handle):
            handle.write(b"ASARHELPER")
            return 281136128

        vendor = {"resources/app.asar": (0, 4, False), "chrome-sandbox": (4, 6, True)}
        with (tempfile.TemporaryDirectory() as directory, patch.object(image.release, "fetch"),
              patch.object(image.client, "unpack", side_effect=unpack),
              patch.object(image, "validated", return_value=vendor),
              patch.object(core, "fetch", return_value=modules) as fetch):
            work = Path(directory)
            (work / "base.gz").write_bytes(gzip.compress(b""))
            images = image.prepare(work, work, map(run.layout, run.CORE + run.NODE))
            self.assertEqual(set(images), {"core", "node"})
            ordinary, node = self.records(images["core"]), self.records(images["node"])
            fetch.assert_called_once_with(work)
        self.assertEqual(ordinary["opt/Discord/chrome-sandbox"], (stat.S_IFREG | 0o4755, 0, 0, b"HELPER"))
        self.assertTrue(ordinary.items() <= node.items())
        prefix = "opt/Discord/resources/node_modules"
        self.assertFalse(any(path.startswith(prefix) for path in ordinary))
        extra = {}
        for name in node.keys() - ordinary.keys():
            mode, uid, gid, data = node[name]
            self.assertEqual((uid, gid), (0, 0))
            if stat.S_ISDIR(mode):
                self.assertEqual(mode, stat.S_IFDIR | 0o755)
                self.assertTrue(name == prefix or name.startswith(prefix + "/"))
            else:
                self.assertEqual(mode, stat.S_IFREG | 0o444)
                self.assertTrue(name.startswith(prefix + "/" + core.MODULE + "/"))
                extra[name.removeprefix(prefix + "/")] = data
        self.assertEqual(extra, {k: v for k, v in modules.items() if k != "installed.json"})
        self.assertTrue(all("opt/Discord/" + name in node for name in guest.NODE_WATCH.values()))

    def test_bundled_root_contains_the_same_verified_resource_tree_without_node_modules(self):
        modules = core.members(distribution(reviewed=True))
        with (tempfile.TemporaryDirectory() as directory, patch.object(image.release, "fetch"),
              patch.object(image.client, "unpack", return_value=281136128),
              patch.object(image, "validated", return_value={}),
              patch.object(core, "fetch", return_value=modules) as fetch):
            work = Path(directory)
            (work / "base.gz").write_bytes(gzip.compress(b""))
            images = image.prepare(work, work, map(run.layout, run.CORE + run.BUNDLED))
            self.assertEqual(set(images), {"core", "bundled"})
            ordinary, bundled = self.records(images["core"]), self.records(images["bundled"])
            fetch.assert_called_once_with(work)
        self.assertTrue(ordinary.items() <= bundled.items())
        self.assertFalse(any("node_modules" in name for name in bundled))
        expected = {"opt/Discord/resources/modules/" + name: (stat.S_IFREG | 0o444, 0, 0, data)
                    for name, data in modules.items() if name != "installed.json"}
        extra = {name: value for name, value in bundled.items()
                 if name not in ordinary and stat.S_ISREG(value[0])}
        self.assertEqual(extra, expected)
        for label, name in guest.BUNDLED_WATCH.items():
            self.assertIn("opt/Discord/" + name, extra)
            self.assertIn(guest.ROOT / name, guest.LOOKUPS["resource_modules"])
            self.assertNotIn(label, guest.watched("node"))
            self.assertNotIn(label, guest.watched("core"))
            self.assertIn(label, guest.watched("bundled"))
            with (patch.object(image, "validated", return_value={name: (0, 1, False)}),
                  self.assertRaises(ValueError)):
                image.append(io.BytesIO(), io.BytesIO(), "bundled")

    def test_bundled_launch_is_offline_and_its_open_cannot_be_relabelled_as_node(self):
        for mode in run.BUNDLED:
            args = run.command(Path("base"), Path("initrd"), mode, "kvm")
            self.assertEqual(args[args.index("-nic") + 1], "none")
            self.assertIn("reference_layout=bundled", args[-1])
            self.assertIn(f"reference_jitless={int(mode.endswith('_jitless'))}", args[-1])
            data = dict(jitless=mode.endswith("_jitless"), layout="bundled",
                        open_ms={"program": 0, "bundled_entry": 3}, present_ms={}, window_ms=None,
                        frame_ms=None, observed_ms=20, exit_code=1,
                        module_table=guest.lookup_table({k: dict(status="unavailable") for k in guest.TRACE_CALLS}))

            def packet():
                return b"LINUX1 " + base64.b64encode(json.dumps(data).encode()) + b" \n"

            self.assertEqual(run.checked(packet(), mode)[0]["open_ms"]["bundled_entry"], 3)
            data["layout"] = "node"
            with self.assertRaises(ValueError):
                run.checked(packet(), mode.replace("bundled", "node"))

    def test_existing_resource_never_gets_replaced(self):
        for path in ("resources", "resources/node_modules", *guest.NODE_WATCH.values()):
            with (self.subTest(path=path), patch.object(image, "validated", return_value={path: (0, 1, False)}),
                  patch.object(core, "fetch") as fetch, self.assertRaises(ValueError)):
                image.append(io.BytesIO(), io.BytesIO(), "node")
            fetch.assert_not_called()

    def test_node_opens_are_separate_from_the_profile_and_metadata_checks(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(guest, "CORE_WATCH", {}):
            root = Path(directory)
            for path in guest.watched("node").values():
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).touch()
            watcher = guest.Opens(root, "node")
            try:
                seen = {}
                for path in guest.NODE_WATCH.values():
                    (root / path).stat()
                watcher.read(seen, 1)
                self.assertEqual(seen, {})
                for label, path in guest.NODE_WATCH.items():
                    (root / path).read_bytes()
                    watcher.read(seen, 2)
                    self.assertEqual(seen[label], 2)
                self.assertEqual(set(seen), set(guest.NODE_WATCH))
            finally:
                watcher.close()

    def test_only_the_paired_node_control_can_report_an_extra_module_open(self):
        for mode in run.NODE:
            args = run.command(Path("base"), Path("initrd"), mode, "kvm")
            self.assertEqual(args[args.index("-nic") + 1], "none")
            self.assertIn("reference_layout=node", args[-1])
            self.assertIn(f"reference_jitless={int(mode.endswith('_jitless'))}", args[-1])

            def packet(layout, table=True):
                data = dict(jitless=mode.endswith("_jitless"), layout=layout, open_ms={"program": 0, "node_entry": 3},
                            present_ms={"configuration": 0, "profile": 0, "modules": 0},
                            window_ms=None, frame_ms=None, observed_ms=20, exit_code=1)
                if table:
                    data["module_table"] = guest.lookup_table(
                        {name: dict(status="unavailable") for name in guest.TRACE_CALLS})
                return b"LINUX1 " + base64.b64encode(json.dumps(data).encode()) + b" \n"

            fields, frame = run.checked(packet("node"), mode)
            self.assertEqual(fields["open_ms"]["node_entry"], 3)
            self.assertIsNone(frame)
            for data, target in ((packet("core"), mode.replace("node", "core")),
                                 (packet("core"), mode), (packet("node", False), mode)):
                with self.assertRaises(ValueError):
                    run.checked(data, target)

    def test_cli_preserves_the_existing_core_pair_and_explicitly_selects_the_new_control(self):
        for option, expected in (("--core", run.CORE), ("--compare-node", run.CORE + run.NODE),
                                 ("--compare-resources", run.CORE + run.BUNDLED)):
            with (tempfile.TemporaryDirectory() as folder,
                  patch.object(sys, "argv", ["run", "base", str(Path(folder) / "out"), option]),
                  patch.object(image, "prepare", return_value={"core": "first", "node": "second", "bundled": "third"}),
                  patch.object(run, "boot", return_value=True) as boot):
                run.main()
                self.assertEqual([call.args[2] for call in boot.call_args_list], list(expected))
                for call in boot.call_args_list:
                    name = run.layout(call.args[2])
                    self.assertEqual(call.args[1], {"core": "first", "node": "second", "bundled": "third"}[name])
