"""Freshness checks use the production JS selection without compiling or fetching."""
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
import runpy
import shutil
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
ENGINE = Path("crates/orbita-js/engine")
DOM = Path("crates/orbita-ui/src/apps/browser/script")
BUILDER = Path("scripts/build-js.py")
METER = Path("crates/orbita-modules/examples/prepare-js.rs")
CANVAS = Path("apps/browser/src/canvas.js")


class ReactorFreshness(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        shutil.copytree(ROOT / ENGINE, self.root / ENGINE)
        for source in (ROOT / BUILDER, ROOT / METER, ROOT / CANVAS, *(ROOT / DOM).glob("*.js")):
            target = self.root / source.relative_to(ROOT)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)

    def check(self):
        script = str(self.root / BUILDER)
        with (patch.object(sys, "argv", [script, "--check"]),
              patch("urllib.request.urlopen", side_effect=AssertionError("network")),
              patch("subprocess.run", side_effect=AssertionError("compiler")),
              redirect_stdout(StringIO())):
            runpy.run_path(script, run_name="__main__")

    def rejects_edit(self, name):
        path = self.root / name
        saved = path.read_bytes()
        path.write_bytes(saved + b"\n")
        with self.assertRaisesRegex(SystemExit, "Stale QuickJS reactor"):
            self.check()
        self.assertEqual(path.read_bytes(), saved + b"\n")
        path.write_bytes(saved)

    def test_selected_dom_and_shared_canvas_are_inputs(self):
        for name in (DOM / "dom.js", DOM / "bridge.js", CANVAS):
            with self.subTest(name=name):
                self.rejects_edit(name)

    def test_unselected_script_sdk_document_v8_worker_and_tests_are_independent(self):
        for name in (DOM / "unused.js", DOM / "tests/implementation.js",
                     "apps/browser/src/dom.js", "scripts/fixtures/elf/v8-worker.cc"):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("// Independent source\n", encoding="ascii")
        self.check()

    def test_replaced_reactor_adapter_or_metering_code_is_rejected(self):
        for name in (ENGINE / "engine.wasm.zlib", ENGINE / "realm.c", ENGINE / "inspect.inc", METER):
            with self.subTest(name=name):
                self.rejects_edit(name)

    def test_check_never_repairs_the_manifest(self):
        path = self.root / ENGINE / "engine.sha256.json"
        path.write_bytes(b"{}")
        with self.assertRaisesRegex(SystemExit, "Stale QuickJS reactor"):
            self.check()
        self.assertEqual(path.read_bytes(), b"{}")
        path.unlink()
        with self.assertRaisesRegex(SystemExit, "Cannot verify"):
            self.check()
        self.assertFalse(path.exists())


if __name__ == "__main__":
    unittest.main()
