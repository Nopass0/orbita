"""Offline tests for the V8 15.8 host-side builder."""
import gzip
import hashlib
import io
from pathlib import Path
import runpy
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import v8_static

build = runpy.run_path(str(Path(__file__).with_name("v8-fixture.py")))


class StaticV8(unittest.TestCase):
    def test_worker_never_combines_external_page_or_trace(self):
        for args in (dict(worker=False), dict(worker=True, trace=True),
                     dict(worker=True, vue=Path("untrusted.js"))):
            with self.assertRaises(ValueError):
                build["archive"](Path("unused"), Path("."), static=True, **args)

    def test_native_image_is_exclusive_and_never_uses_debian_shared_objects(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            output = root / "v8.orbimg"
            with patch.object(v8_static, "compile_worker", return_value=root / "linked") as compile, \
                    patch("subprocess.run") as run:
                build["native_worker"](output, root / "cache", root / "builder")
                self.assertTrue(compile.call_args.kwargs["native"])
                self.assertEqual([x.args[0][1] for x in run.call_args_list], ["import", "verify"])
                self.assertEqual(run.call_args_list[0].args[0][2:], [root / "linked", output])
                output.write_bytes(b"existing")
                for bad in [output, root / "v8.tgz"]:
                    with self.assertRaises(ValueError):
                        build["native_worker"](bad, root / "cache", root / "builder")
                self.assertEqual(output.read_bytes(), b"existing")

    def test_bounded_inflation_and_second_digest(self):
        data = b"example"
        with tempfile.TemporaryDirectory() as directory, patch.multiple(
            v8_static, LIB_SIZE=len(data), LIB_SHA256=hashlib.sha256(data).hexdigest()
        ):
            root = Path(directory)
            for i, content in enumerate((data, data[:-1], data + b"x", b"corrupt")):
                source, dest = root / "sample.gz", root / str(i)
                source.write_bytes(gzip.compress(content, mtime=0))
                if i:
                    with self.assertRaises(ValueError):
                        v8_static.library(source, dest)
                else:
                    v8_static.library(source, dest)
                    self.assertEqual(dest.read_bytes(), data)

    def test_header_extraction_rejects_traversal_and_symlinks(self):
        for name, link in (("v8.h", True), ("../outside", False),
                           ("/absolute", False), ("v8.h", False)):
            with tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                source = root / "sample.crate"
                with tarfile.open(source, "w:gz") as bundle:
                    entry = tarfile.TarInfo("v8-158.1.0/v8/include/" + name)
                    if link:
                        entry.type = tarfile.SYMTYPE
                        entry.linkname = "../outside"
                    else:
                        entry.size = 6
                    bundle.addfile(entry, io.BytesIO(b"sample"))
                dest = root / "headers"
                if name != "v8.h" or link:
                    with self.assertRaises(ValueError):
                        v8_static.headers(source, dest)
                else:
                    v8_static.headers(source, dest)
                    self.assertEqual((dest / "v8.h").read_bytes(), b"sample")
                self.assertFalse((root / "outside").exists())


if __name__ == "__main__":
    unittest.main()
