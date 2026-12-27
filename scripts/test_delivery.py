"""Production delivery must exclude unrelated smoke fixtures and stale packages."""
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch

stage = runpy.run_path(str(Path(__file__).with_name("stage-esp.py")))["stage"]
runtime = runpy.run_path(str(Path(__file__).with_name("build-std-app.py")))["runtime_objects"]


class DeliveryTests(unittest.TestCase):
    def test_stock_only_across_rebuilds(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            target = root / "target"
            files = target / "orbita-pkg"
            files.mkdir(parents=True)
            kernel = target / "x86_64-orbita-uefi/release/orbita-kernel.efi"
            kernel.parent.mkdir(parents=True)
            kernel.write_bytes(b"efi")
            (target / "orbita-pkg.img").write_bytes(b"stock")
            manifest = target / "orbita-pkg.list"
            for name in ("video", "browser", "cpu-probe"):
                (files / (name + ".orbpkg")).write_text(name)
            worker = "v8-engine.orbimg"
            (files / worker).write_bytes(b"ORBIMG\x02\x01worker")
            manifest.write_text(f"video.orbpkg\nbrowser.orbpkg\n{worker}")
            stage(root)
            esp = target / "orbita-esp/pkg"
            self.assertEqual({p.name for p in esp.iterdir()}, {"browser.orbpkg", "video.orbpkg", worker})
            self.assertEqual((esp / worker).read_bytes(), (files / worker).read_bytes())
            self.assertEqual((root / "dist/orbita-pkg.img").read_bytes(), b"stock")
            for bad in ["../video.orbpkg", "elf.orbpkg", "v8-engine.orbpkg", "v8-engine.orbimg",
                        "V8-ENGINE.ORBIMG", "other.orbimg"]:
                manifest.write_text(f"{bad}\n{worker}")
                with self.assertRaises(ValueError):
                    stage(root)
            manifest.write_text("video.orbpkg")
            with self.assertRaisesRegex(ValueError, "missing v8-engine"):
                stage(root)
            manifest.write_text(f"browser.orbpkg\n{worker}")
            (esp / "ELF.ORBPKG").write_text("stale")
            (esp / "old.ORBIMG").write_text("not managed by the stock build")
            with self.assertRaisesRegex(ValueError, "unexpected process"):
                stage(root)
            self.assertTrue((esp / "video.orbpkg").is_file())
            (esp / "old.ORBIMG").unlink()
            stage(root)
            self.assertEqual({p.name for p in esp.iterdir()}, {"browser.orbpkg", worker})
            self.assertTrue((files / "cpu-probe.orbpkg").is_file())
            (files / worker).write_bytes(b"\x7fELF")
            with self.assertRaises(ValueError):
                stage(root)
            self.assertEqual((esp / worker).read_bytes(), b"ORBIMG\x02\x01worker")

    def test_existing_linked_directories_are_rejected_before_creating_boot(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            esp = root / "target/orbita-esp"
            esp.mkdir(parents=True)
            elsewhere = root / "other"
            elsewhere.mkdir()
            try:
                (esp / "EFI").symlink_to(elsewhere, target_is_directory=True)
            except OSError:
                self.skipTest("directory symlinks unavailable")
            with self.assertRaisesRegex(ValueError, "staging directory"):
                stage(root)
            self.assertEqual(list(elsewhere.iterdir()), [])

    def test_object_cache_rebuilds_on_header_and_flag_changes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            unit, header = root / "source.c", root / "api.h"
            unit.write_text("source")
            header.write_text("header")
            def compile_unit(_, command, **kwargs):
                command[-1].write_bytes(b"obj")
            with patch.dict(runtime.__globals__, {"start_tool": compile_unit}):
                first = runtime(root, [unit], [unit], [header])
                self.assertEqual(first, runtime(root, [unit], [unit], [header]))
                self.assertNotEqual(first, runtime(root, [unit, "-O2"], [unit], [header]))
                header.write_text("new")
                self.assertNotEqual(first, runtime(root, [unit], [unit], [header]))
