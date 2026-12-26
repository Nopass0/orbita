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
            manifest.write_text("video.orbpkg\nbrowser.orbpkg")
            stage(root)
            esp = target / "orbita-esp/pkg"
            self.assertEqual({p.name for p in esp.iterdir()}, {"browser.orbpkg", "video.orbpkg"})
            self.assertEqual((root / "dist/orbita-pkg.img").read_bytes(), b"stock")
            manifest.write_text("../video.orbpkg")
            with self.assertRaises(ValueError):
                stage(root)
            manifest.write_text("browser.orbpkg")
            stage(root)
            self.assertEqual([p.name for p in esp.iterdir()], ["browser.orbpkg"])
            self.assertTrue((files / "cpu-probe.orbpkg").is_file())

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
