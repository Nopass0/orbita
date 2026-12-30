"""Offline checks for publication of an ordinary executable USB image."""
import argparse
from contextlib import redirect_stderr
import io
from pathlib import Path
import hashlib
import runpy
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import desktop_usb


API = runpy.run_path(str(Path(__file__).with_name("make-desktop-usb.py")))
SAMPLE = runpy.run_path(str(Path(__file__).with_name("test_make_live_usb.py")))["sample_efi"]
BUILD = API["build"]
MIB = API["MIB"]


class DesktopUsbTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.efi = self.root / "boot.efi"
        self.efi.write_bytes(SAMPLE() + b"usb: protected BOT capacity=")
        self.system = self.root / "system.tar"
        self.index = self.root / "desktop.idx"
        for file, lock, data in [(self.system, "source-desktop.lock", b"archive"),
                                 (self.index, "source-desktop-index.lock", b"page hashes")]:
            file.write_bytes(data)
            (self.root / lock).write_text(f"{len(data)} {hashlib.sha256(data).hexdigest()}\n")
        self.program = self.root / "MyProgram"
        self.program.write_bytes(bytes(range(256)) * (MIB // 256))
        self.out = self.root / "new.img"
        pins = patch.dict(BUILD.__globals__, PROFILE=self.root)
        pins.start()
        self.addCleanup(pins.stop)

    def test_large_efi_is_for_the_protected_disk_only(self):
        live = runpy.run_path(str(Path(__file__).with_name("make-live-usb.py")))
        self.assertEqual(live["MAX_LOADER"], 64 * MIB)
        self.assertEqual(live["MAX_PROTECTED_LOADER"], 112 * MIB)
        # Exercise both limits with small byte arrays, preserving the PE checks.
        verify = live["verify_protected_loader"]
        source = self.efi.read_bytes()
        with patch.dict(verify.__globals__, MAX_LOADER=len(source)-1, MAX_PROTECTED_LOADER=len(source)):
            verify(source)
            with self.assertRaises(ValueError):
                live["verify_loader"](source)
            with self.assertRaises(ValueError):
                verify(source + b"x")
            with self.assertRaisesRegex(ValueError, "protected USB"):
                verify(SAMPLE())
            with self.assertRaisesRegex(ValueError, "PE header"):
                verify(source.replace(b"PE\0\0", b"XX\0\0"))
        with self.efi.open("wb") as f:
            f.truncate(live["MAX_PROTECTED_LOADER"] + 1)
        with self.assertRaises(ValueError):
            desktop_usb.create(self.out, self.efi, [])
        self.assertFalse(self.out.exists())

    def build(self, *programs):
        return BUILD(self.out, self.efi, self.system, self.index, programs)

    def test_supplement_is_explicit_requires_index_and_binds_both_files(self):
        full = (self.efi, self.system, self.index, [self.program])
        with patch.dict(BUILD.__globals__, EXTRA_PROFILE=self.root):
            ordinary = API["plan"](*full)
            for archive, index in [(None, None), (self.system, None)]:
                with self.assertRaisesRegex(ValueError, "--extra requires"):
                    API["plan"](self.efi, archive, index, [self.program], extra=self.root)
            names = [("extra.tar", "source-desktop-extra.lock", b"libraries"),
                     ("extra.idx", "source-desktop-extra-index.lock", b"index")]
            for name, lock, data in names:
                (self.root / lock).write_text(f"{len(data)} {hashlib.sha256(data).hexdigest()}\n")
            with self.assertRaises(FileNotFoundError):
                API["plan"](*full, extra=self.root)
            for name, _, data in names:
                (self.root / name).write_bytes(data)
            files, hashes = API["plan"](*full, extra=self.root)
            self.assertEqual([target for _, target in files[2:4]], ["/system/extra.tar", "/system/extra.idx"])
            self.assertEqual(len(hashes), len(ordinary[1]) + 2)
            for name, _, data in names:
                path = self.root / name
                path.write_bytes(b"!" * len(data))
                with self.assertRaisesRegex(ValueError, "wrong pinned content"):
                    API["plan"](*full, extra=self.root)
                path.unlink()
                path.symlink_to(self.index)
                with self.assertRaisesRegex(ValueError, "regular input"):
                    API["plan"](*full, extra=self.root)
                path.unlink()
                path.write_bytes(data)
            self.assertEqual(API["plan"](*full), ordinary)

    def test_resources_are_data_for_one_exact_program(self):
        source = self.root / "input.conf"
        source.write_bytes(b"channel=stable\n")
        original = self.root / "player"
        original.write_bytes(b"x" * 4096)
        inputs = (self.efi, None, None, [original])
        files, hashes = API["plan"](*inputs, resources=[
            ("player", "launcher.conf", source), ("player", "locales/en-US.pak", source)])
        self.assertEqual([p for _, p in files], [
            "/programs/player", "/programs/player.files/launcher.conf",
            "/programs/player.files/locales/en-US.pak"])
        self.assertEqual(hashes["/programs/player.files/launcher.conf"][0], 15)
        self.assertEqual(desktop_usb.program_directories(hashes),
                         ["/programs", "/programs/player.files", "/programs/player.files/locales"])
        self.assertEqual(API["plan"](*inputs)[0], files[:1])

    def test_resource_names_sizes_links_and_executable_headers(self):
        source = self.root / "input"
        source.write_bytes(b"data")
        def plan(*names, owner="MyProgram", file=source, other=()):
            return API["resource_files"]([self.program, *other],
                                         [(owner, name, file) for name in names])
        for bad in ["a", "updater_bootstrap", "x.so", "a.exe", "a.orbimg", "hidden.sh",
                    ".x.txt", "x./en.pak", "x/y/z.bin", "/x.txt", "../x.dat", "x/../a.conf",
                    "./x.bin", "x//y.bin", "x\\y.bin", "myprogram/en.pak", "x$y.txt", ""]:
            with self.assertRaises(ValueError, msg=bad):
                plan(bad)
        for owner in ["myprogram", "../MyProgram", "other", "/programs/MyProgram"]:
            with self.assertRaises(ValueError):
                plan("a.conf", owner=owner)
        for names in [["a.pak", "A.PAK"], ["A/a.pak", "a/b.pak"],
                      ["dir.pak", "dir.pak/a.pak"], ["dir.pak/a.pak", "dir.pak"],
                      [f"x{i}.dat" for i in range(33)]]:
            with self.assertRaises(ValueError):
                plan(*names)
        with self.assertRaises(ValueError):
            plan("a.conf", other=[self.root / "myprogram.FILES"])
        link = self.root / "input.bin"
        link.symlink_to(source)
        with self.assertRaises(ValueError):
            plan("a.conf", file=link)
        alias = self.root / "alias"
        alias.symlink_to(self.root, target_is_directory=True)
        with self.assertRaises(ValueError):
            plan("a.conf", file=alias / source.name)
        for data in [b"", b"\x7fELF", b"#!", b"MZ", b"ORBIMG3"]:
            source.write_bytes(data)
            with self.assertRaises(ValueError):
                plan("a.pak")
        source.write_bytes(b"data")
        with source.open("r+b") as stream:
            stream.truncate(32 * MIB)
        plan("a.bin", "b.pak", "c.dat")
        with self.assertRaises(ValueError):
            plan("a.bin", "b.pak", "c.dat", "d.pak")
        with source.open("r+b") as stream:
            stream.truncate(32 * MIB + 1)
        with self.assertRaises(ValueError):
            plan("a.bin")

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mdir", "mmd", "mkfs.fat")),
                         "requires dosfstools and mtools")
    def test_resource_round_trip_on_real_fat(self):
        owner = self.root / "player"
        owner.write_bytes(b"x" * 4096)
        data = self.root / "one"
        data.write_bytes(b"immutable bytes")
        result = BUILD(self.out, self.efi, None, None, [owner], compact_fat=True,
                       resources=[("player", "launcher.conf", data),
                                  ("player", "locales/en-US.pak", data)])
        self.assertEqual(result["files"]["/programs/player.files/launcher.conf"]["bytes"], 15)
        self.assertEqual(result["files"]["/programs/player.files/locales/en-US.pak"]["sha256"],
                         hashlib.sha256(data.read_bytes()).hexdigest())
        self.assertEqual(result["files"]["/programs/player"]["bytes"], 4096)

    def test_program_names_follow_the_kernel_delivery_contract(self):
        for name in ("A", "Telegram", "my-app_x64+4.5", "x" * 248):
            self.assertEqual(API["program_path"](Path(name)), "/programs/" + name)
        for name in (".", "..", "ELF", "V8-Engine", "-v", ".secret", "A.orBimG", "alias.",
                     "file name", "a:b", "a\\b", "программа", "x" * 249):
            with self.subTest(name=name), self.assertRaises(ValueError):
                API["program_path"](Path(name))

    def test_explicit_full_system_does_not_need_an_index_or_its_lock(self):
        self.index.unlink()
        (self.root / "source-desktop-index.lock").unlink()
        values = (self.efi, self.system, None, [self.program])
        files, expected = API["plan"](*values)
        self.assertEqual([name for _, name in files], [API["VOLUME"], "/programs/MyProgram"])
        self.assertNotIn(API["DIRECTORY"], expected)
        # A missing requested index never silently selects full mode.
        with self.assertRaises(FileNotFoundError):
            API["plan"](self.efi, self.system, self.index, [self.program])
        self.program.write_bytes(b"short")
        with self.assertRaisesRegex(ValueError, "4096 bytes to 320"):
            API["plan"](*values)
        self.program.write_bytes(bytes(MIB))
        self.system.write_bytes(b"Archive")
        with self.assertRaisesRegex(ValueError, "pinned content"):
            API["plan"](*values)

    def test_preserve_original_bytes_on_both_sides_of_the_profile_boundary(self):
        small = self.root / "SmallProgram"
        for index in (None, self.index):
            for size in (4096, 31328, MIB - 1):
                with self.subTest(indexed=index is not None, size=size):
                    data = bytes(range(256)) * (size // 256) + bytes(range(size % 256))
                    small.write_bytes(data)
                    files, expected = API["plan"](self.efi, self.system, index, [small, self.program])
                    self.assertEqual(files[-2:], [(small, "/programs/SmallProgram"),
                                                  (self.program, "/programs/MyProgram")])
                    self.assertEqual(expected["/programs/SmallProgram"], (size, hashlib.sha256(data).hexdigest()))
                    self.assertEqual(expected["/programs/MyProgram"][0], MIB)
            small.write_bytes(bytes(4095))
            with self.assertRaisesRegex(ValueError, "4096 bytes"):
                API["plan"](self.efi, self.system, index, [self.program, small])

    def test_embedded_mode_has_no_dependencies_and_excludes_one_mib(self):
        for path in self.root.glob("*.lock"):
            path.unlink()
        other = self.root / "Minimum"
        other.write_bytes(bytes(4096))
        self.program.write_bytes(bytes(MIB - 1))
        files, expected = API["plan"](self.efi, None, None, [other, self.program])
        self.assertEqual(files, [(other, "/programs/Minimum"), (self.program, "/programs/MyProgram")])
        self.assertEqual(set(expected), {API["LOADER"], "/programs/Minimum", "/programs/MyProgram"})
        with self.assertRaisesRegex(ValueError, "index requires"):
            API["plan"](self.efi, None, self.index, [other])
        self.program.write_bytes(bytes(MIB))
        with self.assertRaisesRegex(ValueError, "1 MiB or more"):
            API["plan"](self.efi, None, None, [other, self.program])

    def test_embedded_mode_excludes_the_archive_and_index_at_the_cli(self):
        argv = ["usb", "--efi", "efi", "--program", "test", "--out", "new"]
        for opts in (["--embedded-system", "--system", "tar"], ["--embedded-system", "--index", "idx"],
                     ["--full-system"], ["--index", "idx"], ["--embedded-system", "--full-system"]):
            with patch.object(sys, "argv", argv + opts), redirect_stderr(io.StringIO()), \
                    self.assertRaises(SystemExit):
                API["main"]()

    def test_embedded_mode_rejects_unexpected_system_files(self):
        check = API["require_archive_only"]
        with patch.object(subprocess, "check_output", return_value=b""):
            check("disk", embedded=True)
        with patch.object(subprocess, "check_output", return_value=b"::/system/desktop.tar\n"), \
                self.assertRaises(ValueError):
            check("disk", embedded=True)

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mdir", "mmd", "mkfs.fat")),
                         "needs mtools and dosfstools")
    def test_embedded_only_minimum_program_on_real_fat(self):
        self.program.write_bytes(bytes(range(256)) * 16)
        result = BUILD(self.out, self.efi, None, None, [self.program])
        self.assertEqual(set(result["files"]), {API["LOADER"], "/programs/MyProgram"})
        API["require_archive_only"](desktop_usb.partition(self.out), embedded=True)
        self.assertEqual(API["readback"](self.out, "/programs/MyProgram"), API["identify"](self.program, 4096))

    def test_archive_only_rejects_missing_extra_or_unreadable_directory_entries(self):
        check = API["require_archive_only"]
        for listing in (b"", b"::/system/desktop.idx\n", b"::/system/desktop.tar\n::/system/desktop.idx\n",
                        b"::/system/desktop.tar\n::/system/DESKTOP.TAR\n"):
            with patch.object(subprocess, "check_output", return_value=listing), self.assertRaises(ValueError):
                check("disk")
        with patch.object(subprocess, "check_output", side_effect=subprocess.CalledProcessError(1, "mdir")), \
                self.assertRaises(subprocess.CalledProcessError):
            check("disk")

    def test_choose_exactly_one_system_profile(self):
        parser = argparse.ArgumentParser()
        API["system_mode"](parser)
        self.assertIsNone(parser.parse_args(["--full-system"]).index)
        self.assertEqual(parser.parse_args(["--index", str(self.index)]).index, self.index)
        for args in ([], ["--index", str(self.index), "--full-system"]):
            with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                parser.parse_args(args)

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mdir", "mmd", "mkfs.fat")),
                         "needs mtools and dosfstools")
    def test_full_system_publishes_only_the_checked_tar_on_real_fat(self):
        self.index.unlink()
        (self.root / "source-desktop-index.lock").unlink()
        result = BUILD(self.out, self.efi, self.system, None, [self.program])
        self.assertEqual(set(result["files"]), {API["LOADER"], API["VOLUME"], "/programs/MyProgram"})
        API["require_archive_only"](desktop_usb.partition(self.out))
        for path, name in [(self.program, "/programs/MyProgram"), (self.system, API["VOLUME"])]:
            self.assertEqual(API["readback"](self.out, name), API["identify"](path, path.stat().st_size))

    def test_no_empty_catalog_alias_special_file_or_bad_sizes(self):
        with self.assertRaises(ValueError):
            self.build()
        for alias in (self.program, self.root / "MYprogram"):
            with self.assertRaisesRegex(ValueError, "duplicate"):
                self.build(self.program, alias)
        alias = self.root / "shortcut"
        alias.symlink_to(self.program)
        for bad in (alias, self.root, self.index):
            with self.assertRaises(ValueError):
                self.build(bad)
        big = self.root / "big"
        other = self.root / "other"
        for file, size in [(big, 321 * MIB), (other, 256 * MIB)]:
            with file.open("xb") as stream:
                stream.truncate(size)
        with self.assertRaisesRegex(ValueError, "320"):
            self.build(big)
        with big.open("r+b") as stream:
            stream.truncate(320 * MIB)
        with self.assertRaisesRegex(ValueError, "partition"):
            self.build(big, other)
        self.assertFalse(self.out.exists())

    def test_pins_cover_both_files_and_ordinary_file_types(self):
        for file in (self.system, self.index):
            original = file.read_bytes()
            for data in (original[:-1], b"\0" * len(original)):
                file.write_bytes(data)
                with self.assertRaises(ValueError):
                    self.build(self.program)
            file.write_bytes(original)
        self.assertFalse(self.out.exists())

    def test_never_overwrite_existing_or_dangling_output(self):
        self.out.write_bytes(b"keep")
        with self.assertRaises(FileExistsError):
            self.build(self.program)
        self.assertEqual(self.out.read_bytes(), b"keep")
        self.out = self.root / "link"
        self.out.symlink_to(self.root / "absent")
        with self.assertRaises(FileExistsError):
            self.build(self.program)
        self.assertTrue(self.out.is_symlink())
        self.assertFalse(self.out.exists())

    def test_failure_or_race_preserves_the_destination(self):
        def stage(image, *_):
            with image.open("xb") as stream:
                stream.truncate(desktop_usb.CAPACITY * 512)

        with patch.object(desktop_usb, "create", stage), patch.dict(
                BUILD.__globals__, readback=lambda *args: (1, "changed")):
            with self.assertRaisesRegex(ValueError, "readback"):
                self.build(self.program)
        self.assertFalse(self.out.exists())

        def raced(image, name):
            if not self.out.exists():
                self.out.write_bytes(b"already here")
            source = {API["LOADER"]: self.efi, API["VOLUME"]: self.system,
                      API["DIRECTORY"]: self.index, "/programs/MyProgram": self.program}[name]
            return API["identify"](source, source.stat().st_size)

        with patch.object(desktop_usb, "create", stage), patch.dict(BUILD.__globals__, readback=raced):
            with self.assertRaises(FileExistsError):
                self.build(self.program)
        self.assertEqual(self.out.read_bytes(), b"already here")
        self.assertEqual(list(self.root.glob(".orbita-*")), [])

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mmd", "mkfs.fat")),
                         "needs mtools and dosfstools")
    def test_reopens_the_real_fat_image_with_two_distinct_original_files(self):
        other = self.root / "AnotherExecutable.x86_64"
        other.write_bytes(b"two" * (MIB // 3 + 5))
        third = self.root / "SmallProgram"
        third.write_bytes(b"test" * (31328 // 4))
        result = self.build(self.program, other, third)
        self.assertEqual(result["bytes"], self.out.stat().st_size)
        self.assertTrue(result["write_protection_required"])
        self.assertEqual(len(result["files"]), 6)
        for program in (self.program, other, third):
            name = "/programs/" + program.name
            actual = API["readback"](self.out, name)
            self.assertEqual(actual, (program.stat().st_size, hashlib.sha256(program.read_bytes()).hexdigest()))
            self.assertEqual(result["files"][name]["sha256"], actual[1])

    def test_compact_partition_respects_allocations_and_falls_back_to_full_size(self):
        for size, mib in [(1, 66), (65, 66), (66, 132), (131, 132), (132, 264),
                          (262, 264), (264, 448), (320, 448)]:
            sizes = {API["LOADER"]: 4096, "/programs/a": size * MIB}
            self.assertEqual(desktop_usb.compact_sectors(sizes), mib * 2048)
        # Per-file rounding and long names can exhaust space even if the
        # sum of all byte lengths appears to fit on the small volume.
        sizes = {API["LOADER"]: 64 * MIB}
        sizes.update({"/programs/" + str(i) + "a" * 240: 4097 for i in range(300)})
        self.assertLess(sum(sizes.values()), 66 * MIB)
        self.assertEqual(desktop_usb.compact_sectors(sizes), 132 * 2048)

    def test_small_device_log_must_match_the_exact_selected_capacity_and_protection(self):
        for sectors in desktop_usb.LAYOUTS:
            log = (f"usb: protected BOT capacity={desktop_usb.START + sectors + 2048} "
                   f"partition={desktop_usb.START} sectors={sectors} lun=0 fixed=true wp=true\n"
                   "desktop-volume: programs=1 deferred=true\n")
            desktop_usb.require_protected(log, sectors=sectors)
            for source, change in [("fixed=true", "fixed=false"), ("wp=true", "wp=false"),
                                   ("capacity=", "capacity=1"), ("partition=", "partition=1"),
                                   ("sectors=", "sectors=1")]:
                with self.assertRaises(ValueError):
                    desktop_usb.require_protected(log.replace(source, change), sectors=sectors)
            if sectors != desktop_usb.SECTORS:
                with self.assertRaises(ValueError):
                    desktop_usb.require_protected(log)
        for unsupported in (True, 4096, 66.0 * 2048, desktop_usb.SECTORS + 1):
            with self.assertRaises(ValueError):
                desktop_usb.cluster_sectors(unsupported)

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mmd", "mkfs.fat")),
                         "needs mtools and dosfstools")
    def test_every_actual_mirrored_volume_is_fat32_and_keeps_the_same_program(self):
        import struct
        self.program.write_bytes(bytes(31328))
        name = "/programs/" + self.program.name
        for sectors, spc in desktop_usb.LAYOUTS.items():
            image = self.root / str(sectors)
            layout = desktop_usb.create(image, self.efi, [(self.program, name)], sectors=sectors)
            self.assertEqual(image.stat().st_size, layout["capacity"] * 512)
            self.assertEqual(layout["sectors"], sectors)
            self.assertEqual(layout["sectors_per_cluster"], spc)
            self.assertGreaterEqual(layout["clusters"], 65525)
            self.assertEqual(API["readback"](image, name), API["identify"](self.program, 31328))
            with image.open("r+b") as stream:
                stream.seek(desktop_usb.START * 512)
                boot = stream.read(512)
                for at in (11, 13, 14, 16, 17, 19, 22, 28, 32, 39, 40, 47, 510):
                    bad = bytearray(boot)
                    bad[at] ^= 1
                    with self.assertRaises(ValueError):
                        desktop_usb.fat32_layout(bad, sectors)
                stride = struct.unpack_from("<I", boot, 36)[0]
                stream.seek((desktop_usb.START + 32 + stride) * 512 + layout["mirror_bytes"] // 2 - 1)
                value = stream.read(1)[0]
                stream.seek(-1, 1)
                stream.write(bytes([value ^ 1]))
                with self.assertRaisesRegex(ValueError, "mirrors"):
                    desktop_usb.verify_fat32(stream, boot, sectors)

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mdir", "mmd", "mkfs.fat")),
                         "needs mtools and dosfstools")
    def test_optional_small_build_publishes_only_a_complete_verified_image(self):
        self.program.write_bytes(bytes(31328))
        with patch.object(desktop_usb, "verify_fat32", side_effect=ValueError("bad FAT")):
            with self.assertRaisesRegex(ValueError, "bad FAT"):
                BUILD(self.out, self.efi, None, None, [self.program], compact_fat=True)
        self.assertFalse(self.out.exists())
        result = BUILD(self.out, self.efi, None, None, [self.program], compact_fat=True)
        self.assertEqual(result["fat32"]["sectors"], 66 * 2048)
        self.assertEqual(result["bytes"], 68 * MIB)
        self.assertEqual(result["fat32"]["capacity"] * 512, result["bytes"])
        self.assertEqual(set(result["files"]), {API["LOADER"], "/programs/MyProgram"})


if __name__ == "__main__":
    unittest.main()
