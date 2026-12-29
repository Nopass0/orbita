"""The optional desktop supplement is fully independent of the base image."""
import hashlib
import io
import os
from pathlib import Path
import re
import runpy
import tarfile
import tempfile
import unittest
from unittest.mock import patch


HERE = Path(__file__).resolve().parent
API = runpy.run_path(str(HERE / "build-source-desktop-extra.py"))
CONFIG = API["profile"].__globals__


def sample(rows):
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w") as tar:
        for name, target in rows:
            info = tarfile.TarInfo(API["LIB"] + name)
            if target:
                info.type, info.linkname = tarfile.SYMTYPE, target
                tar.addfile(info)
            else:
                info.size = 4
                tar.addfile(info, io.BytesIO(b"data"))
    return data.getvalue()


class Supplement(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def test_exact_reader_ids_and_debian_pins(self):
        from test_source_desktop_split import LIBRARIES
        table = API["profile"]()
        keys = {key for key, _ in table.values()}
        self.assertEqual(len(API["packages"](keys)), 24)
        direct = set()
        for line in API["MANIFEST"].read_text().splitlines():
            if not line.startswith(("#", "-")):
                bit, _, name, *_ = line.split()
                self.assertEqual(LIBRARIES[int(bit)], name)
                direct.add(name)
        self.assertEqual(direct, set(table).intersection(LIBRARIES))
        code = HERE.parent / "crates/orbita-compat/src/native/image/source/desktop.rs"
        mask = re.search(r"^const INSTALLED: u64 = (0x[0-9a-f_]+);$", code.read_text(), re.M)
        self.assertEqual({n for i, n in enumerate(LIBRARIES)
                          if not int(mask.group(1), 16) & (1 << i)}, direct)

    def test_reject_unknown_duplicate_or_unreachable_dependency(self):
        spec = API["MANIFEST"].read_text()
        path = self.root / "replaced.list"
        with patch.dict(CONFIG, MANIFEST=path):
            for changed in (spec.replace("libc.so.6", "libunknown.so.4", 1),
                            spec.replace("21 deb-", "25 deb-", 1),
                            spec.replace(" libdrm.so.2 libexpat.so.1", " libexpat.so.1"),
                            spec.replace("libasound.so.2", "../libasound.so.2")):
                path.write_text(changed)
                with self.assertRaises(ValueError):
                    API["profile"]()

    def test_only_an_exact_pinned_regular_package_is_read(self):
        pin = "module.deb", 4, hashlib.sha256(b"good").hexdigest()
        p = self.root / pin[0]
        with patch.dict(CONFIG, deb_data=lambda b: ("tar", b)):
            for payload in (b"bad!", b"good?", b"", b"no"):
                p.write_bytes(payload)
                with self.assertRaises(ValueError):
                    API["contents"](self.root, pin)
            p.write_bytes(b"good")
            self.assertEqual(API["contents"](self.root, pin), b"good")
            p.rename(self.root / "other.deb")
            p.symlink_to("other.deb")
            with self.assertRaises(ValueError):
                API["contents"](self.root, pin)

    def test_only_same_directory_aliases_to_regular_modules(self):
        self.assertEqual(API["member"](sample([("a", "b"), ("b", "")]), "a"), b"data")
        for bad in ([("a", "a")], [("a", "../b")], [("a", "/b")],
                    [("a", "b")], [("a", ""), ("a", "")], [("b", "")]):
            with self.assertRaises(ValueError):
                API["member"](sample(bad), "a")

    def test_dependencies_must_match_before_conversion(self):
        with patch.dict(CONFIG, needed=lambda *args, **kwargs: {"libc.so.6"}):
            with self.assertRaisesRegex(ValueError, "different library dependencies"):
                API["convert"](None, "liba.so.1", {"libx.so.1"}, b"data")

    def test_existing_output_directory_never_changes(self):
        original = self.root / "extra.idx"
        original.write_bytes(b"unchanged")
        with patch.dict(CONFIG, build=lambda *args: (b"tar", b"index")):
            with self.assertRaises(FileExistsError):
                API["publish"](None, None, self.root)
            self.assertEqual(original.read_bytes(), b"unchanged")
            self.assertFalse((self.root / "extra.tar").exists())
            with patch("os.fsync", side_effect=[None, OSError("write failed")]):
                with self.assertRaises(OSError):
                    API["publish"](None, None, self.root / "new")
            self.assertFalse((self.root / "new").exists())
            API["publish"](None, None, self.root / "new")
            self.assertEqual((self.root / "new/extra.tar").read_bytes(), b"tar")
            self.assertEqual((self.root / "new/extra.idx").read_bytes(), b"index")

    @unittest.skipUnless(os.environ.get("ORBITA_DESKTOP_EXTRA_CACHE")
                         and os.environ.get("ORBITA_SOURCE_MODULE"), "requires 24 pinned DEBs and source_module")
    def test_local_debs_exact_supplement_and_index(self):
        tar, index = API["build"](Path(os.environ["ORBITA_DESKTOP_EXTRA_CACHE"]),
                                  Path(os.environ["ORBITA_SOURCE_MODULE"]))
        encode = API["INDEX"]["encode"]
        self.assertEqual(index, encode(io.BytesIO(tar), extra=True))
        with self.assertRaises(ValueError):
            encode(io.BytesIO(tar))
        with self.assertRaises(ValueError):
            encode(io.BytesIO(tar[:-1] + b"!"), extra=True)
        self.assertEqual(index[16:48], hashlib.sha256(tar).digest())
        with tarfile.open(fileobj=io.BytesIO(tar), mode="r:") as archive:
            self.assertEqual([m.name for m in archive],
                             [API["LIB"] + n for n in API["profile"]()])
            for m in archive:
                self.assertTrue(m.isfile() and m.mode == 0o555)
                with archive.extractfile(m) as f:
                    self.assertEqual(f.read(8), b"ORBIMG\x04\x01")


if __name__ == "__main__":
    unittest.main()
