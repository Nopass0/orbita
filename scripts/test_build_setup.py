"""Host packaging tests with simulated EFI files and no disks or network."""
from pathlib import Path
from itertools import product
import hashlib
import importlib.util
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

if __package__:
    from . import native_v8
else:
    import native_v8

spec = importlib.util.spec_from_file_location("setup_build", Path(__file__).with_name("build-setup.py"))
setup = importlib.util.module_from_spec(spec)
spec.loader.exec_module(setup)


class TestBuild(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory(dir=setup.ROOT)
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.folder = self.root / "output" / setup.DIST
        self.folder.mkdir(parents=True)
        self.files = [self.root / name for name in setup.FIRMWARE]
        for file in self.files:
            file.write_bytes(b"EFI test " + file.name.encode("ascii"))

    def image(self, builder, action, boot, demo, system, output):
        self.assertEqual((builder, action), ("builder", "image"))
        self.assertEqual([x.name for x in (boot, demo, system)], list(setup.FIRMWARE))
        self.assertFalse(output.exists())
        with output.open("xb") as fp:
            fp.write(b"".join(path.read_bytes() for path in (boot, demo, system)))

    def test_reject_stale_components_without_replacing_the_install_media(self):
        ready = self.folder / setup.IMAGE
        ready.write_bytes(b"previous image")
        for path in self.files:
            saved = path.read_bytes()
            with self.subTest(name=path.name), patch.object(setup, "command") as command:
                path.write_bytes(saved + b"orbita-compat/src/native/pie.rs")
                with self.assertRaisesRegex(ValueError, "Linux source importer"):
                    setup.publish("unused", *self.files, self.folder)
                command.assert_not_called()
                self.assertEqual(ready.read_bytes(), b"previous image")
                self.assertFalse((self.folder.parent / "Orbita-Setup.zip").exists())
                path.write_bytes(saved)

    def test_only_declared_inputs_and_checksums_are_published(self):
        (self.folder / "stale.txt").write_bytes(b"private")
        with patch.object(setup, "command", self.image):
            setup.publish("builder", *self.files, self.folder)
        with ZipFile(self.folder.parent / "Orbita-Setup.zip") as archive:
            files = set(archive.namelist())
            self.assertEqual(files, {*setup.FIRMWARE, setup.IMAGE, "SHA256SUMS", "setup.md",
                                    "Orbita-Setup-USB.ps1", "Orbita-UsbTarget.ps1"})
            sums = archive.read("SHA256SUMS").decode("ascii").splitlines()
            self.assertEqual(len(sums), len(files) - 1)
            for line in sums:
                value, file = line.split("  ", 1)
                files.remove(file)
                self.assertEqual(hashlib.sha256(archive.read(file)).hexdigest(), value)
                self.assertEqual(archive.read(file), (self.folder / file).read_bytes())
            self.assertEqual(files, {"SHA256SUMS"})

    def test_guide_and_diagnostics_use_separate_profile(self):
        with patch.object(setup, "command", self.image):
            setup.publish("builder", *self.files, self.folder, test_kit=True)
        self.assertFalse((self.folder.parent / "Orbita-Setup.zip").exists())
        with ZipFile(self.folder.parent / "Orbita-Setup-Test.zip") as archive:
            guide = archive.read("Start.md")
            self.assertEqual(guide, (setup.ROOT / "assets/test-kit/Старт.md").read_bytes())
            self.assertIn(hashlib.sha256(guide).hexdigest() + "  Start.md",
                          archive.read("SHA256SUMS").decode().splitlines())

    def test_failed_image_keeps_last_published_files(self):
        old = self.folder / "BOOTX64.EFI"
        old.write_bytes(b"old")
        with patch.object(setup, "command", side_effect=RuntimeError("invalid kit")):
            with self.assertRaises(RuntimeError):
                setup.publish("builder", *self.files, self.folder)
        self.assertEqual(old.read_bytes(), b"old")
        self.assertEqual(list(self.folder.iterdir()), [old])
        self.assertFalse((self.folder.parent / "Orbita-Setup.zip").exists())

    def test_root_or_external_output_not_accepted(self):
        for path in (setup.ROOT, setup.ROOT.parent):
            with self.assertRaises(ValueError):
                setup.publish("unused", *self.files, path)

    def test_worker_must_be_a_local_image_before_compiling(self):
        for path in (self.root / "missing.orbimg", self.files[0], self.folder):
            with self.assertRaises(ValueError), patch.object(setup, "command") as command:
                setup.build(self.root, v8_native=path)
            command.assert_not_called()

    def test_commands_require_a_local_directory_before_compiling(self):
        for path in (self.root / "missing", self.files[0]):
            with self.assertRaises(ValueError), patch.object(setup, "command") as command:
                setup.build(self.root, commands=path)
            command.assert_not_called()

    def test_trace_has_distinct_build_flags(self):
        native = self.root / "engine.orbimg"
        native.write_bytes(b"worker" + native_v8.browser_source() + b"\0")
        for trace, test_kit, standalone, commands in product((False, True), repeat=4):
            suffix = b",test-kit" if test_kit else b""
            suffix += b",v8-browser,v8-inline-url"
            cache = self.root / f"{trace}-{test_kit}-{standalone}-{commands}"
            built = cache / setup.TARGET / "release"
            built.mkdir(parents=True)
            payload = built / "orbita-kernel.efi"
            payload.write_bytes(b"unused")
            builds = []
            def compile_step(*args, **kwargs):
                builds.append(tuple(map(str, args)))
                if "kernel" in args:
                    self.assertIn("--no-default-features", args)
                    stock = "orbita-v8-browser-pkg.img"
                    self.assertEqual(Path(kwargs["env"]["ORBITA_LIVE_PACKAGES"]).name,
                                     "orbita-commands-pkg.img" if commands else stock)
                    payload.write_bytes(args[args.index("--features") + 1].encode())
                elif "--target" in args:
                    env = kwargs["env"]
                    self.assertEqual(Path(env["ORBITA_SETUP_DEMO"]).read_bytes(), b"live-usb-ram-only" + suffix)
                    self.assertEqual(Path(env["ORBITA_SETUP_SYSTEM"]).read_bytes(), b"installed" + suffix)
                    self.assertIn("wizard,trace" if trace else "wizard", args)

            with (patch.object(setup, "command", compile_step), patch.object(setup, "check_v8") as audit,
                  patch.dict("os.environ", {"ORBITA_V8_NATIVE": str(native)})):
                host, loader, demo, installed = setup.build(
                    cache, trace, test_kit, native if standalone else None, self.root if commands else None)
            self.assertEqual([c.args[0].name for c in audit.call_args_list],
                             ["DEMO.EFI", "SYSTEM.EFI"])
            expected = ("--v8-browser", str(native))
            if commands:
                expected += ("--commands", str(self.root.resolve()))
            self.assertEqual(builds[0][builds[0].index("pack-all") + 1:], expected)
            self.assertEqual(len(builds), 5)
            self.assertTrue(all("--locked" in args for args in builds))
            self.assertEqual(loader, built / "orbita-setup.efi")
            self.assertEqual((demo.name, installed.name), ("DEMO.EFI", "SYSTEM.EFI"))
            self.assertEqual(host.parent, cache / "release")


if __name__ == "__main__":
    unittest.main()
