"""Offline assertions for the desktop system-only archive and source verification."""
from pathlib import Path
import hashlib
import io
import os
import runpy
import tarfile
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
API = runpy.run_path(str(HERE / "build-source-desktop.py"))
BUILDER = API["build"].__globals__
BLOCK = API["BLOCK"]


def ready(body):
    rows = b"".join(hashlib.sha256(body[i:i + BLOCK]).digest() for i in range(0, len(body), BLOCK))
    table = b"ORBRDY01" + len(body).to_bytes(8, "little") + bytes(32) + rows
    return f"{len(body)} {hashlib.sha256(table).hexdigest()}\n", table + body


class DesktopCatalog(unittest.TestCase):
    @unittest.skipUnless(os.environ.get("ORBITA_DESKTOP_SYSTEM_VOLUME"), "requires a pinned desktop.tar")
    def test_split_mask_matches_the_exact_system_archive(self):
        # The bit order is fixed by the assembly fixtures. No archive member
        # names, symbols or offsets are accepted from a client or a web page.
        import re
        from test_source_desktop_split import LIBRARIES
        source = HERE.parent / "crates/orbita-compat/src/native/image/source/desktop.rs"
        mask = re.search(r"^const INSTALLED: u64 = (0x[0-9a-f_]+);$", source.read_text(), re.M)
        self.assertIsNotNone(mask)
        actual = 0
        with Path(os.environ["ORBITA_DESKTOP_SYSTEM_VOLUME"]).open("rb") as stream:
            size, digest = API["lock"](API["VOLUME_LOCK"], 64 << 20)
            self.assertEqual(os.fstat(stream.fileno()).st_size, size)
            self.assertEqual(hashlib.file_digest(stream, "sha256").hexdigest(), digest)
            stream.seek(0)
            with tarfile.open(fileobj=stream, mode="r:") as archive:
                members = {m.name: m for m in archive}
                for i, name in enumerate(LIBRARIES):
                    item = members.get(API["LIB"] + "/" + name)
                    if item is None:
                        continue
                    with archive.extractfile(item) as f:
                        expected = 3 if name == "ld-linux-x86-64.so.2" else 4
                        self.assertEqual(f.read(8), b"ORBIMG" + bytes([expected, 1]))
                    actual |= 1 << i
        self.assertEqual(actual, int(mask.group(1), 16))


class Digest:
    def __init__(self):
        self.total = 0
        self.hash = hashlib.sha256()

    def tell(self):
        return self.total

    def write(self, data):
        self.total += len(data)
        self.hash.update(data)
        return len(data)


class SystemVolume(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.lock = self.root / "input.lock"
        self.input = self.root / "input.ready"
        self.output = self.root / "system.tar"
        change = patch.dict(BUILDER, SOURCE_LOCK=self.lock)
        change.start()
        self.addCleanup(change.stop)

    def test_table_length_and_all_blocks_precede_selection(self):
        text, profile = ready(bytes(BLOCK + 512))
        self.lock.write_text(text)
        for data in (profile[:-1], profile + b"x", b"X" + profile[1:],
                     profile[:48] + b"!" + profile[49:], profile[:-1] + b"x"):
            self.input.write_bytes(data)
            with self.assertRaises(ValueError):
                API["build"](self.input, self.output)
            self.assertFalse(self.output.exists())
        self.input.write_bytes(profile)
        with self.input.open("r+b", buffering=0) as file:
            checked = API["Checked"](file)
            file.seek(-1, 2)
            file.write(b"x")
            checked.seek(BLOCK)
            with self.assertRaisesRegex(ValueError, "block"):
                checked.read(1)

    def test_only_selected_library_and_data_directories_are_candidates(self):
        role = API["role"]
        for path in ("Telegram/Telegram", "Telegram/Updater", "Telegram/TelegramHelpers/TelegramWidgetHelper",
                     "usr/bin/locale", "usr/bin/getent", "usr/sbin/ldconfig", "usr/bin/libc.so.6",
                     "usr/lib/x86_64-linux-gnu/libgtk-3-0t64/gtk-query-immodules-3.0",
                     "usr/lib/x86_64-linux-gnu/gdk-pixbuf-2.0/gdk-pixbuf-query-loaders",
                     "usr/lib/x86_64-linux-gnu/glib-2.0/gio-launch-desktop",
                     "usr/lib/x86_64-linux-gnu/glib-2.0/gio-querymodules",
                     "usr/lib/x86_64-linux-gnu/glib-2.0/glib-compile-schemas"):
            self.assertIsNone(role(path))
        self.assertEqual(role(API["LOADER"]), "linker")
        self.assertEqual(role(API["LIB"] + "/libc.so.6"), "library")
        self.assertEqual(role(API["XKB"] + "rules/base"), "data")

    def test_dangling_or_cyclic_links_and_unexpected_members_fail(self):
        path = API["LIB"] + "/libc.so.6"
        for target in ("other.so", "libc.so.6"):
            with self.assertRaises(ValueError):
                API["directory"]({path: ("link", target, None)})
        member = tarfile.TarInfo(path)
        member.size = 1024
        with self.assertRaisesRegex(ValueError, "different"):
            API["select"]([member])
        with self.assertRaisesRegex(ValueError, "invalid"):
            API["select"]([member, member])
        for target in ("/bin/sh", "../helper"):
            link = tarfile.TarInfo(path)
            link.type = tarfile.SYMTYPE
            link.linkname = target
            with self.assertRaisesRegex(ValueError, "invalid"):
                API["select"]([link])

    def test_no_other_program_can_masquerade_as_data_or_library(self):
        for path, kind in ((API["LIB"] + "/libc.so.6", "library"), (API["XKB"] + "rules/base", "data")):
            for payload in (b"ORBIMG\x03\x01", b"\x7fELF\x02\x01\x01\x03"):
                raw = io.BytesIO()
                with tarfile.open(fileobj=raw, mode="w") as archive:
                    info = tarfile.TarInfo(path)
                    info.size = len(payload)
                    archive.addfile(info, io.BytesIO(payload))
                raw.seek(0)
                identity = API["directory"]({path: (kind, "", None)})
                with patch.dict(BUILDER, COUNTS={kind: 1}, DIRECTORY_SHA256=identity):
                    with self.assertRaisesRegex(ValueError, "module|executable"):
                        API["emit"](raw, io.BytesIO())

    def test_standalone_build_does_not_download_a_desktop_program(self):
        selected = API["system_packages"]
        lib = ("deb-libc", 20, "a" * 64, "https://deb.debian.org/debian/pool/libc.deb")
        client = ("telegram", 1000, "b" * 64, "https://github.com/vendor/archive.tar.xz")
        self.assertEqual(list(selected([client, lib])), [lib])
        self.assertEqual(list(selected([client])), [])
        for row in [("program", *lib[1:]), (*lib[:-1], client[3]), ("deb-a", 0, *lib[2:])]:
            with self.assertRaises(ValueError):
                list(selected([row]))

    @unittest.skipUnless(os.environ.get("ORBITA_SOURCE_MODULE"), "requires pinned Debian packages and linker")
    def test_standalone_and_offline_pins_match_without_overwrite(self):
        cache = Path(os.environ["ORBITA_DESKTOP_DEBS"])
        tool = Path(os.environ["ORBITA_SOURCE_MODULE"])
        editor = Path(os.environ["ORBITA_LINKER"])
        built = API["from_packages"](cache, self.output, tool, editor)
        expected = API["lock"](API["VOLUME_LOCK"], 64 << 20)
        self.assertEqual(built, expected)
        self.assertEqual(hashlib.sha256(self.output.read_bytes()).hexdigest(), expected[1])
        with self.assertRaises(FileExistsError):
            API["from_packages"](cache, self.output, tool, editor)
        self.assertEqual(hashlib.sha256(self.output.read_bytes()).hexdigest(), expected[1])

    @unittest.skipUnless(os.environ.get("ORBITA_DESKTOP_PROFILE"), "requires the pinned local input")
    def test_full_input_builds_exactly_the_pinned_application_free_system(self):
        output = Digest()
        source = Path(os.environ["ORBITA_DESKTOP_PROFILE"])
        with patch.dict(BUILDER, SOURCE_LOCK=API["SOURCE_LOCK"]):
            with source.open("rb") as file:
                API["emit"](API["Checked"](file), output)
        self.assertEqual((output.total, output.hash.hexdigest()), API["lock"](API["VOLUME_LOCK"], 64 << 20))


if __name__ == "__main__":
    unittest.main()
