"""Host-only DEB checks. No package program or maintainer script is run."""
from contextlib import redirect_stdout
from io import BytesIO, StringIO
import hashlib
import json
import lzma
import struct
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import deb_command as dc
import steam_bootstrap as steam
import steam_runtime as runtime


ENTRY = PurePosixPath("usr/share/discord/Discord")
CODE = b"\x7fELF\x02\x01\x01" + bytes(9) + b"\x03\x00\x3e\x00"


def record(key, data=b"", mode=0o644, link=None):
    item = tarfile.TarInfo(str(key))
    item.size = len(data)
    item.mode = mode
    if link is not None:
        item.type = tarfile.SYMTYPE
        item.linkname = link
    return item, BytesIO(data)


def tar(*files):
    raw = BytesIO()
    with tarfile.open(fileobj=raw, mode="w") as archive:
        for item, reader in files:
            archive.addfile(item, reader)
    return raw.getvalue()


def deb(path, *files, arch="amd64", name="discord"):
    """Create a tiny uncompressed local Debian archive for dpkg-deb."""
    control = (f"Package: {name}\nVersion: 1.2.3\nArchitecture: {arch}\n"
               "Maintainer: Test <test@example.invalid>\nDescription: Test\n"
               "Depends: liba | libb,\n libc\n")
    meta = tar(record("./control", control.encode()), record("./postinst", b"not executable"))
    with path.open("xb") as f:
        f.write(b"!<arch>\n")
        for part, blob in (("debian-binary", b"2.0\n"), ("control.tar", meta), ("data.tar", tar(*files))):
            f.write(f"{part:<16}{0:<12}{0:<6}{0:<6}{100644:<8}{len(blob):<10}\x60\n".encode())
            f.write(blob)


class TestSelection(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.picked = dc.Selection(self.root, ENTRY, [], [])
        self.deb = self.root / "sample.deb"

    def feed(self, *files):
        with tarfile.open(fileobj=BytesIO(tar(*files))) as source:
            for item in source:
                self.picked.accept(PurePosixPath(item.name), item, source, primary=True)

    def test_unsafe_and_ambiguous_names(self):
        for path in ("", "a/b/", "../out", "/usr", "./file", "a//b", "x/../q", r"x\y"):
            with self.subTest(path=path), self.assertRaises(ValueError):
                dc.relative(path)
        for name in ("elf", "v8-ENGINE", "Telegram", ".x", "a" * 249, "-bad"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                dc.Selection(self.root, ENTRY.parent / name, [], [])
        for helper in ("x/y", "lib.so.1", "discord", "a b", "telegram"):
            with self.subTest(helper=helper), self.assertRaises(ValueError):
                dc.Selection(self.root, ENTRY, [helper], [])
        for name in ("Discord", "Discord/x", "locales/../a", "x/", "a.", "nested" + "/a" * 32):
            with self.subTest(name=name), self.assertRaises(ValueError):
                dc.Selection(self.root, ENTRY, [], [name])
        with self.assertRaises(ValueError):
            dc.Selection(self.root, ENTRY, ["side"], ["side/x"])

    def test_only_requested_payloads_and_ordinary_inert_files(self):
        self.picked = dc.Selection(self.root, ENTRY, ["side"], ["locales/ru.pak"])
        self.feed(record(ENTRY, CODE, 0o755), record(ENTRY.parent / "side", CODE, 0o755),
                  record(ENTRY.parent / "locales/ru.pak", b"data"), record("etc/not-requested"),
                  record("usr/bin/discord", link="/some/other/file"))
        self.assertEqual(set(self.picked.members), set(self.picked.wanted))
        self.assertTrue(all(not p.is_symlink() and p.is_file() and not p.stat().st_mode & 0o111
                            for p in self.picked.members.values()))
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            self.feed(record(ENTRY, CODE, 0o755))

    def test_no_links_privilege_or_executable_as_data(self):
        for entry in (record(ENTRY, link="/usr/bin/true"), record(ENTRY, CODE, 0o4755),
                      record(ENTRY, CODE, 0o2755), record(ENTRY, CODE, 0o644)):
            with self.assertRaisesRegex(ValueError, "unprivileged"):
                self.feed(entry)
        self.picked = dc.Selection(self.root, ENTRY, [], ["image.pak"])
        with self.assertRaisesRegex(ValueError, "unprivileged"):
            self.feed(record(ENTRY.parent / "image.pak", b"hello", 0o755))
        self.feed(record(ENTRY.parent / "image.pak", CODE))
        with self.assertRaisesRegex(ValueError, "not a resource"):
            dc.closure(self.picked, {"missing_files": []})

    def test_aliases_are_local_ordinary_names_only(self):
        d = Path(dc.LIBDIRS[0])
        for link in ("/usr/lib/lib.so", "../lib.so", "not-a-library"):
            with self.assertRaisesRegex(ValueError, "alias"):
                self.feed(record(d / "a.so", link=link))
        self.feed(record(d / "a.so", link="a.so.2"), record(d / "a.so.2", CODE),
                  record(d / "x.so", link="y.so"), record(d / "y.so", link="x.so"))
        self.assertEqual(self.picked.library("a.so").read_bytes(), CODE)
        self.assertIsNone(self.picked.library("absent.so"))
        with self.assertRaisesRegex(ValueError, "cyclic"):
            self.picked.library("y.so")

    def test_all_missing_libraries_and_resources(self):
        self.picked = dc.Selection(self.root, ENTRY, ["report"], ["icon.png"])
        self.feed(record(ENTRY, CODE, 0o755), record("usr/lib/a.so", CODE))
        report = {"missing_files": [], "missing_libraries": []}
        with patch.object(dc, "needed", side_effect=[{"a.so", "c.so"}, {"a.so", "missing.so"}]):
            dc.closure(self.picked, report)
        self.assertEqual(report["libraries"], ["a.so"])
        self.assertEqual(report["missing_libraries"], ["c.so", "missing.so"])
        self.assertEqual(report["missing_files"], ["/usr/share/discord/report", "/usr/share/discord/icon.png"])

    def test_incompatible_objects_and_names_are_rejected(self):
        for head in (CODE[:18] + b"\xb7\0", CODE[:4] + b"\x01" + CODE[5:], CODE[:9]):
            self.deb.write_bytes(head)
            with self.assertRaisesRegex(ValueError, "x86-64"):
                dc.needed(self.deb, "test")
        self.deb.write_bytes(CODE)
        sample = b"Dynamic section at offset 1\n(NEEDED) Shared library: [/usr/lib/a.so]\n"
        with patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0, sample, b"")):
            with self.assertRaisesRegex(ValueError, "dependency name"):
                dc.needed(self.deb, "test")

    def test_only_the_standard_interpreter_is_eligible(self):
        self.deb.write_bytes(CODE)
        sample = b"Dynamic section at offset 1\n[Requesting program interpreter: /opt/loader]\n"
        with patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0, sample, b"")):
            for role in ("program", "helper"):
                with self.assertRaisesRegex(ValueError, "glibc interpreter"):
                    dc.needed(self.deb, "test", role=role)

    def test_normal_glibc_interpreter_and_direct_dependencies(self):
        self.deb.write_bytes(CODE)
        sample = (b"[Requesting program interpreter: /lib64/ld-linux-x86-64.so.2]\n"
                  b"Dynamic section at offset 300 contains 2 entries:\n"
                  b"0x1 (NEEDED) Shared library: [libc.so.6]\n")
        with patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0, sample, b"")):
            self.assertEqual(dc.needed(self.deb, "test", role="program"), {"libc.so.6"})

    def test_data_budget_includes_the_private_name_and_record(self):
        self.picked = dc.Selection(self.root, ENTRY, [], ["photo"])
        self.picked.data_left = 8 + len("/opt/Discord/photo")
        with self.assertRaisesRegex(ValueError, "data size"):
            self.feed(record(ENTRY.parent / "photo", b"t"))

    def test_private_library_is_neither_data_nor_a_global_soname(self):
        name = "plugins/common.so"
        key = ENTRY.parent / name
        self.picked = dc.Selection(self.root, ENTRY, [], [], private=[name])
        # Another package cannot supply this module.
        with tarfile.open(fileobj=BytesIO(tar(record(key, CODE)))) as stream:
            self.picked.accept(key, next(iter(stream)), stream, primary=False)
        self.assertNotIn(key, self.picked.members)
        self.feed(record(ENTRY, CODE, 0o755), record(key, CODE), record("usr/lib/a.so", CODE))
        report = {"missing_files": [], "missing_libraries": []}
        seen = {}

        def scan(path, member, *, role="library"):
            seen[member] = role
            return {ENTRY: set(), key: {"a.so"}, "a.so": {"b.so"}}[member]

        with patch.object(dc, "needed", side_effect=scan):
            libraries = dc.closure(self.picked, report)
        self.assertEqual(seen, {ENTRY: "program", key: "private", "a.so": "library"})
        self.assertEqual(set(libraries), {"a.so"})
        self.assertEqual(report["missing_libraries"], ["b.so"])
        self.assertIsNone(self.picked.library("common.so"))
        self.assertEqual(self.picked.data_left, dc.MAX_DATA)
        builder = self.root / "builder"
        builder.write_bytes(b"test")
        output = self.root / "out/Discord.orbimg"
        output.parent.mkdir()
        commands = []

        def build(cmd, **kw):
            commands.append(cmd[1])
            if cmd[1] == "import-linux":
                self.assertEqual(cmd[5:], ["--private-library", "/opt/Discord/plugins/common.so"])
                self.assertEqual((cmd[2] / cmd[6][1:]).read_bytes(), CODE)
                cmd[4].write_bytes(b"ORBIMG\x05\x01")
            return subprocess.CompletedProcess(cmd, 0, b"", b"")

        with patch.object(subprocess, "run", side_effect=build):
            dc.convert(self.picked, libraries, builder, output)
        self.assertEqual(commands, ["import-linux", "verify"])

    def test_private_library_rejects_aliases_collisions_and_unsafe_selections(self):
        for name in ("", "/tmp/file.so", "../foo.so", ".x.so", "-a/file.so",
                     "a/../b.so", "a/../b.so.0", "foo.so.", "x.dat", "x.so.cfg/",
                     "a/.../b.so", dc.LINKER, "Discord/a.so", "side/b.so"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                dc.Selection(self.root, ENTRY, ["side"], [], private=[name])
        for path in ("plugins", "plugins/common.so", "plugins/common.so/data"):
            with self.assertRaises(ValueError):
                dc.Selection(self.root, ENTRY, [], [path], private=["plugins/common.so"])
        with self.assertRaises(ValueError):
            dc.Selection(self.root, ENTRY, [], [], private=["a.so", "a.so"])
        key = ENTRY.parent / "x.so"
        self.picked = dc.Selection(self.root, ENTRY, [], [], private=["x.so"])
        for entry in (record(key, CODE, 0o4644), record(key, link="other.so")):
            with self.assertRaises(ValueError):
                self.feed(entry)
        self.feed(record(key, CODE), record(ENTRY.parent / "alias.so", link="x.so"))
        self.assertIsNone(self.picked.library("x.so"))
        self.assertIsNone(self.picked.library("alias.so"))

    def test_private_library_requires_dynamic_code_and_no_interpreter(self):
        self.deb.write_bytes(b"inert")
        with self.assertRaisesRegex(ValueError, "dynamic code"):
            dc.needed(self.deb, "sub/lib.so", role="private")
        self.deb.write_bytes(CODE)
        header = b"Dynamic section at offset 1\n(NEEDED) Shared library: [other.so]\n"
        result = subprocess.CompletedProcess([], 0, header, b"")
        with patch.object(subprocess, "run", return_value=result):
            self.assertEqual(dc.needed(self.deb, "sub/lib.so", role="private"), {"other.so"})
            result.stdout += b"[Requesting program interpreter: /ld.so]\n"
            with self.assertRaisesRegex(ValueError, "interpreter"):
                dc.needed(self.deb, "sub/lib.so", role="private")

    def test_dlopen_rejects_paths_reserved_names_and_duplicate_roots(self):
        for name in ("", "..", ".", "a.so.", "/usr/lib/a.so", dc.LINKER, "a..so.0",
                     r"dir\a.so", "$ORIGIN/a.so", "token.some", "z" * 253 + ".so"):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "dlopen"):
                dc.Selection(self.root, ENTRY, [], [], [name])
        for names in (["a.so"] * 2, [f"lib{i}.so" for i in range(513)]):
            with self.assertRaisesRegex(ValueError, "dlopen"):
                dc.Selection(self.root, ENTRY, [], [], names)

    def test_dlopen_requires_the_matching_unique_soname(self):
        self.deb.write_bytes(CODE)
        header = b"Dynamic section at offset 1\n(NEEDED) Shared library: [libffi.so.8]\n"
        tag = b"(SONAME) Library soname: [libinput.so.1]\n"
        for data in (b"", tag * 2, tag.replace(b".1", b".2"), b"(SONAME) malformed\n"):
            result = subprocess.CompletedProcess([], 0, header + data, b"")
            with patch.object(subprocess, "run", return_value=result), self.assertRaisesRegex(
                    ValueError, "DT_SONAME"):
                dc.needed(self.deb, "libinput.so.1", role="dlopen")
        result = subprocess.CompletedProcess([], 0, header + tag, b"")
        with patch.object(subprocess, "run", return_value=result):
            self.assertEqual(dc.needed(self.deb, "libinput.so.1", role="dlopen"), {"libffi.so.8"})

    def test_dlopen_resolves_local_aliases_cycles_and_missing_transitive_modules(self):
        self.picked = dc.Selection(self.root, ENTRY, [], [], ["extra.so", "absent.so"])
        self.feed(record(ENTRY, CODE, 0o755), record("usr/lib/extra.so", link="extra.so.0"),
                  record("usr/lib/extra.so.0", CODE), record("usr/lib/dep.so", CODE),
                  record("usr/lib/unused.so", CODE))
        report = {"missing_files": [], "missing_libraries": []}
        calls = {}

        def scan(path, key, *, role="library"):
            self.assertNotIn(key, calls)
            calls[key] = role
            return {ENTRY: set(), "extra.so": {"dep.so"}, "dep.so": {"other.so", "extra.so"}}[key]

        with patch.object(dc, "needed", side_effect=scan):
            files = dc.closure(self.picked, report)
        self.assertEqual(calls, {ENTRY: "program", "extra.so": "dlopen", "dep.so": "library"})
        self.assertEqual(report["missing_libraries"], ["absent.so", "other.so"])
        self.assertEqual(report["libraries"], ["dep.so", "extra.so"])
        self.assertEqual(files["extra.so"], self.picked.members[PurePosixPath("usr/lib/extra.so.0")])

    def test_convert_forwards_explicit_roots_and_preserves_helpers_and_resources(self):
        builder = self.root / "builder"
        builder.write_bytes(b"test")
        output = self.root / "out" / "Discord.orbimg"
        output.parent.mkdir()
        self.picked = dc.Selection(self.root, ENTRY, ["side"], ["logo"], ["b.so.0", "a.so"])
        self.feed(record(ENTRY, CODE, 0o755), record(ENTRY.parent / "side", CODE, 0o755),
                  record(ENTRY.parent / "logo", b"logo"))
        commands = []

        def build(cmd, **kw):
            commands.append(cmd)
            if cmd[1] == "import-linux":
                cmd[4].write_bytes(b"ORBIMG\x05\x01")
            return subprocess.CompletedProcess(cmd, 0, b"", b"")

        with patch.object(subprocess, "run", side_effect=build):
            dc.convert(self.picked, {}, builder, output)
        self.assertEqual(commands[0][5:], ["--dlopen", "b.so.0", "--dlopen", "a.so",
                                          "--helper", "/opt/Discord/side",
                                          "--resources", "/opt/Discord/logo"])
        self.assertEqual([cmd[1] for cmd in commands], ["import-linux", "verify"])

    def test_existing_output_is_never_replaced(self):
        previous = self.root / "Discord.orbimg"
        previous.write_bytes(b"existing")
        with self.assertRaisesRegex(ValueError, "already exists"):
            dc.convert(self.picked, {}, self.root / "builder", previous)
        self.assertEqual(previous.read_bytes(), b"existing")

    def invoke(self, *more):
        output = StringIO()
        with redirect_stdout(output):
            status = dc.main([str(self.deb), *more])
        result = json.loads(output.getvalue())
        self.assertEqual(status, 1)
        self.assertFalse(result["launched"])
        self.assertEqual(result["status"], "blocked")
        return result

    @unittest.skipUnless(shutil.which("dpkg-deb"), "Debian host tool")
    def test_launcher_links_never_grant_entry_or_expose_unrelated_members(self):
        data = self.steam_dynamic()
        boot = tar(record("./steam.sh", b"#!/bin/bash\n", 0o755),
                   record("ubuntu12_32/steam", data, 0o755),
                   record("ubuntu12_32/lib/libtest.so.3", b"library"),
                   record("ubuntu12_32/lib/libc.so.6", link="other.so"),
                   record("ubuntu12_64/libstdc++.so.6", b"unrelated"),
                   record("ubuntu12_32/../libstdc++.so.6", b"unrelated"),
                   record("ubuntu12_64/steam", link="/host/private"),
                   record("private-name", b"private-value", 0o755))
        deb(self.deb, record("usr/bin/steam", link="../lib/steam/bin_steam.sh"),
            record("usr/lib/steam/bin_steam.sh", b"#!/usr/bin/env bash\n", 0o755),
            record("usr/lib/steam/bootstraplinux_ubuntu12_32.tar.xz", lzma.compress(boot, preset=0)),
            name="steam-launcher")
        self.assertNotIn("steam", self.invoke())  # this file is not pinned
        pin = ("1.2.3", self.deb.stat().st_size, dc.digest(self.deb))
        with (patch.dict(steam.PINS, {"steam-launcher": pin}),
              patch.object(runtime, "SIZE", len(data)),
              patch.object(runtime, "DIGEST", hashlib.sha256(data).hexdigest())):
            report = self.invoke()
            self.assertNotIn("private", json.dumps(report["steam"]))
            self.assertEqual(report["steam"]["link"], "/usr/bin/steam")
            self.assertEqual(report["steam"]["script"]["shell"], "/usr/bin/env bash")
            files = report["steam"]["archive"]["files"]
            self.assertEqual(files["ubuntu12_64/steam"], {"format": "link"})
            self.assertEqual(files["ubuntu12_32/steam"]["format"], "i386")
            self.assertEqual(files["steam.sh"]["format"], "script")
            self.assertEqual(files["ubuntu12_32/steam"]["name_matches"],
                             dict(regular=["libtest.so.3"], links_only=["libc.so.6"],
                                  absent=["ld-linux.so.2", "libstdc++.so.6"]))
            self.assertNotIn("steam", self.invoke("--program", "/usr/bin/steam"))
            self.assertNotIn("steam", self.invoke("--output", str(self.root / "steam.orbimg")))
        self.assertEqual(list(self.root.iterdir()), [self.deb])

    @staticmethod
    def steam_header(bits):
        data = bytearray(512)
        machine, interp = ((3, b"/lib/ld-linux.so.2\0") if bits == 32 else
                           (62, b"/lib64/ld-linux-x86-64.so.2\0"))
        struct.pack_into("<4sBBB9xHHI", data, 0, b"\x7fELF", bits // 32, 1, 1, 3, machine, 1)
        if bits == 32:
            struct.pack_into("<I10xHH", data, 28, 52, 32, 2)
            struct.pack_into("<II8xII", data, 52, 1, 0, 512, 512)
            struct.pack_into("<II8xI", data, 84, 3, 256, len(interp))
        else:
            struct.pack_into("<Q14xHH", data, 32, 64, 56, 2)
            struct.pack_into("<I4xQ16xQQ", data, 64, 1, 0, 512, 512)
            struct.pack_into("<I4xQ16xQ", data, 120, 3, 256, len(interp))
        data[256:256 + len(interp)] = interp
        return bytes(data)

    @classmethod
    def steam_dynamic(cls):
        data = bytearray(cls.steam_header(32))
        struct.pack_into("<I", data, 24, 0x400100)
        struct.pack_into("<HHH", data, 40, 52, 32, 3)
        runtime.PROGRAM.pack_into(data, 52, 1, 0, 0x400000, 0, 512, 512, 5, 4096)
        runtime.PROGRAM.pack_into(data, 84, 3, 256, 0x400100, 0, 19, 19, 4, 1)
        runtime.PROGRAM.pack_into(data, 116, 2, 300, 0x40012C, 0, 48, 48, 6, 4)
        names = b"\0libtest.so.3\0libc.so.6\0libstdc++.so.6\0"
        data[360:360 + len(names)] = names
        for i, pair in enumerate([(5, 0x400168), (10, len(names)), (1, 1), (1, 14), (1, 24), (0, 0)]):
            runtime.DYNAMIC.pack_into(data, 300 + i * 8, *pair)
        return bytes(data)

    def test_steam_dynamic_pointers_are_file_backed_and_client_pinned(self):
        data = self.steam_dynamic()
        with patch.object(runtime, "SIZE", len(data)), patch.object(runtime, "DIGEST", hashlib.sha256(data).hexdigest()):
            self.assertEqual(runtime.client(BytesIO(data)), data)
            for value in (data[:-1], data + b"!", data[:-1] + b"!"):
                with self.assertRaises(ValueError):
                    runtime.client(BytesIO(value))
        info = runtime.describe(data)
        self.assertEqual(info["needed"], ["libc.so.6", "libstdc++.so.6", "libtest.so.3"])
        self.assertEqual(info["executable_segments"], 1)
        self.assertEqual(info["writable_executable_segments"], 0)
        for pos, value in ((4, 2), (18, 62), (24, 0x900000), (28, 500), (72, 10), (76, 4),
                           (120, 301), (124, 0x400126), (132, 47), (256, 1), (304, 360),
                           (308, 5), (312, 0x40000), (320, 0x010101), (340, 1), (361, 47)):
            damaged = bytearray(data)
            struct.pack_into("<I", damaged, pos, value)
            with self.subTest(pos=pos), self.assertRaises(ValueError):
                runtime.describe(damaged)
        self.assertEqual(runtime.describe(data[:76] + b"\x07" + data[77:])["writable_executable_segments"], 1)

    def test_steam_reports_the_inner_client_abi_and_checks_table_bounds(self):
        for bits, path in ((32, "/lib/ld-linux.so.2"), (64, "/lib64/ld-linux-x86-64.so.2")):
            data = self.steam_header(bits)
            result = steam.executable(data, len(data))
            self.assertEqual((result["bits"], result["interpreter"], result["load_segments"]),
                             (bits, path, 1))
            for damaged, size in ((data, 511), (data[:128], 512), (data[:65], 512)):
                with self.assertRaises(ValueError):
                    steam.executable(damaged, size)
            data = data[:18] + bytes([183]) + data[19:]
            self.assertEqual(steam.executable(data, 512), {"format": "other"})

    def test_steam_rejects_corrupt_ambiguous_privileged_and_oversized_bootstraps(self):
        row = lambda mode=0o755: record("steam.sh", b"#!/bin/sh\n", mode)
        data = lzma.compress(tar(row()), preset=0)
        for bad in (data[:-1], data + data, data[:-1] + b"!", b"invalid", lzma.compress(
                tar(row(), row()), preset=0), lzma.compress(tar(row(0o4755)), preset=0)):
            with self.assertRaises(ValueError):
                steam.bootstrap(BytesIO(bad))
        with patch.object(steam, "MAX_UNPACKED", 1024), self.assertRaises(ValueError):
            steam.bootstrap(BytesIO(data))

    def test_steam_matching_entry_only_and_immutable_digest(self):
        pin = steam.PINS["steam-launcher"]
        self.deb.touch()
        with self.deb.open("wb") as out:
            out.truncate(pin[1])
        info = dict(Package="steam-launcher", Version=pin[0], sha256=pin[2])
        script = lambda: record("usr/lib/steam/bin_steam.sh", b"#!/bin/bash\n", 0o755)
        link = lambda target="/usr/lib/steam/bin_steam.sh": record("usr/bin/steam", link=target)

        def inspect(*items, digest=pin[2]):
            def walk(_, accept):
                with tarfile.open(fileobj=BytesIO(tar(*items))) as source:
                    for item in source:
                        accept(PurePosixPath(item.name), item, source)
            return steam.inspect(self.deb, info, walk, lambda _: digest)

        for items in ((script(), link("/host")), (script(), link(), link()),
                      (link(), script(), script()), (link(),), (script(),)):
            with self.assertRaises(ValueError):
                inspect(*items)
        with self.assertRaises(ValueError):
            inspect(link(), script(), digest="0" * 64)
        with self.assertRaises(ValueError):
            inspect(link(), script())  # the archive is missing

    @unittest.skipUnless(shutil.which("dpkg-deb"), "Debian host tool")
    def test_steam_deb_launcher_is_never_a_native_client(self):
        deb(self.deb, record("./usr/games/steam", b"#!/bin/sh\nexit 0\n", 0o755), name="steam-installer")
        report = self.invoke()
        self.assertEqual(report["package"]["Depends"], "liba | libb, libc")
        self.assertIn("launcher", report["reason"])

    @unittest.skipUnless(shutil.which("dpkg-deb"), "Debian host tool")
    def test_wrong_package_architecture(self):
        deb(self.deb, record(ENTRY, CODE, 0o755), arch="i386")
        self.assertIn("expected amd64", self.invoke()["reason"])

    @unittest.skipUnless(shutil.which("dpkg-deb"), "Debian host tool")
    def test_no_fallback_to_host_files(self):
        deb(self.deb, record("./usr/bin/discord", link="/usr/bin/true"))
        self.assertEqual(self.invoke()["missing_files"], ["/usr/share/discord/Discord"])

    @unittest.skipUnless(shutil.which("dpkg-deb"), "Debian host tool")
    def test_noncanonical_deb_member_fails_closed(self):
        deb(self.deb, record("./x/../file", b"data"))
        self.assertIn("invalid relative name", self.invoke()["reason"])
        self.assertEqual(list(self.root.iterdir()), [self.deb])


if __name__ == "__main__":
    unittest.main()
