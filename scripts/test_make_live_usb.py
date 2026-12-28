import importlib.util
from itertools import product
import mmap
import struct
import hashlib
import runpy
import tempfile
import zipfile
import unittest
import zlib
from pathlib import Path

if __package__:
    from . import native_v8
else:
    import native_v8

spec = importlib.util.spec_from_file_location("live", Path(__file__).with_name("make-live-usb.py"))
live = importlib.util.module_from_spec(spec)
spec.loader.exec_module(live)


def sample_efi():
    """Minimal synthetic PE headers and fixture bytes, never executed."""
    pe = bytearray(1337)
    pe[:2] = b"MZ"
    struct.pack_into("<I", pe, 0x3c, 0x80)
    pe[0x80:0x84] = b"PE\0\0"
    struct.pack_into("<H", pe, 0x84, 0x8664)
    struct.pack_into("<H", pe, 0x98, 0x20b)
    struct.pack_into("<H", pe, 0x98 + 68, 10)
    pe[300:300 + len(live.LIVE_MARKER)] = live.LIVE_MARKER
    return pe


class BuildProfile(unittest.TestCase):
    def test_raw_live_image_rejects_stale_loaders_before_writing(self):
        for marker in (b"iced-x86", b"classic link output too large"):
            with self.subTest(marker=marker), tempfile.TemporaryFile() as output:
                with self.assertRaisesRegex(ValueError, "hosted x86 decoder|Linux source importer"):
                    live.write_image(output, sample_efi() + marker)
                self.assertEqual(output.seek(0, 2), 0)

    def test_native_efi_rejects_another_architecture_missing_worker_and_fallbacks(self):
        checker = runpy.run_path(str(Path(__file__).with_name("check_v8_native.py")))
        reactor = b"reactor-fixture"
        good = sample_efi() + checker["DIRECT"]
        inspect = checker["inspect"]
        inspect(good, reactor)
        inspect(good + b"/pkg/elf.orbpkg", reactor)
        for marker in checker["DECODER"]:
            with self.assertRaisesRegex(ValueError, "hosted x86 decoder"):
                inspect(good + marker, reactor)
        for marker in checker["firmware"].IMPORTER:
            with self.assertRaisesRegex(ValueError, "Linux source importer"):
                inspect(good + marker, reactor)
        for marker in checker["LEGACY"]:
            with self.assertRaisesRegex(ValueError, "legacy Linux tools"):
                inspect(good + marker, reactor)
        for bad in (b"", good[:86], sample_efi(), good + reactor,
                    *(good + path for path in checker["ARCHIVE"])):
            with self.assertRaises(ValueError):
                inspect(bad, reactor)
        for at in (0x80, 0x84, 0x98, 0x98 + 68):
            damaged = good.copy()
            damaged[at] ^= 1
            with self.assertRaises(ValueError):
                inspect(damaged, reactor)

    def test_sample_programs_are_opt_in_and_do_not_enable_the_test_kit(self):
        from unittest.mock import Mock, patch
        main = runpy.run_path(str(Path(__file__).with_name("build-live.py")))["main"]
        with tempfile.TemporaryDirectory() as td:
            directory = Path(td).resolve()
            for commands, kit in product((False, True), repeat=2):
                argv = ["build-live.py", "--native-samples"]
                if commands:
                    argv.extend(["--commands", str(directory)])
                if kit:
                    argv.append("--test-kit")
                publish = Mock()
                with (patch("sys.argv", argv), patch("os.chdir"), patch("subprocess.run") as run,
                      patch.dict(main.__globals__, {"publish": publish, "check_v8": Mock(),
                                  "select_v8": lambda _: directory / "v8.orbimg"})):
                    main()
                pack, kernel = run.call_args_list
                self.assertEqual(pack.args[0].count("--native-samples"), 1)
                self.assertEqual("--commands" in pack.args[0], commands)
                self.assertEqual(Path(kernel.kwargs["env"]["ORBITA_LIVE_PACKAGES"]).name,
                                 "orbita-samples-pkg.img")
                flags = kernel.args[0]
                self.assertIn("--no-default-features", flags)
                features = flags[flags.index("--features") + 1].split(",")
                self.assertIn("live-usb", features)
                self.assertEqual("test-kit" in features, kit)
                self.assertEqual(publish.call_args.args[1].name,
                                 "Orbita-Live" + ("-Test" if kit else "") + "-Samples")
                self.assertTrue(publish.call_args.kwargs["native_samples"])

    def test_native_worker_and_delivery_are_always_selected_together(self):
        from unittest.mock import patch
        build = runpy.run_path(str(Path(__file__).with_name("build-live.py")))
        main = build["main"]
        with tempfile.TemporaryDirectory() as td:
            worker = Path(td).resolve() / "standalone.orbimg"
            worker.write_bytes(b"worker" + native_v8.browser_source() + b"\0")
            for kit in (True, False):
                for native, commands in product((True, False), repeat=2):
                    argv = ["build-live.py"] + (["--test-kit"] if kit else [])
                    if native:
                        argv.extend(["--v8-native", str(worker)])
                    if commands:
                        argv.extend(["--commands", str(worker.parent)])
                    checked = []
                    with (patch("sys.argv", argv), patch("os.chdir"), patch("subprocess.run") as run,
                          patch.dict("os.environ", {"ORBITA_V8_NATIVE": str(worker)}),
                          patch.dict(main.__globals__, {"publish": lambda *a, **k: None, "check_v8": checked.append})):
                        main()
                    self.assertEqual([p.name for p in checked], ["orbita-kernel.efi"])
                    self.assertEqual(run.call_count, 2)
                    pack, kernel = run.call_args_list
                    args = pack.args[0]
                    expected = ["--v8-browser", worker]
                    if commands:
                        expected.extend(["--commands", worker.parent])
                    self.assertEqual(args[args.index("pack-all") + 1:], expected)
                    path = Path(kernel.kwargs["env"]["ORBITA_LIVE_PACKAGES"])
                    stock = "orbita-v8-browser-pkg.img"
                    self.assertEqual(path.name, "orbita-commands-pkg.img" if commands else stock)
                    flags = kernel.args[0]
                    self.assertIn("--no-default-features", flags)
                    features = flags[flags.index("--features") + 1].split(",")
                    self.assertIn("live-usb", features)
                    self.assertIn("v8-browser", features)
                    self.assertEqual("test-kit" in features, kit)


class LiveImageTests(unittest.TestCase):
    def image(self, source, profile_mib=live.DEFAULT_PROFILE_MIB):
        # Read through a file mapping. Do not allocate a second 300+ MiB
        # Python buffer for a mostly empty image.
        f = self.enterContext(tempfile.TemporaryFile())
        live.write_image(f, source, profile_mib)
        f.flush()
        return self.enterContext(mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ))

    def test_strict_ram_only_image_has_no_profile_and_rejects_wrong_loader(self):
        source = sample_efi()
        source[300:300 + len(live.LIVE_MARKER)] = bytes(len(live.LIVE_MARKER))
        source[300:300 + len(live.RAM_ONLY_MARKER)] = live.RAM_ONLY_MARKER
        with self.assertRaises(ValueError):
            live.verify_loader(source)
        with self.assertRaises(ValueError):
            live.verify_loader(sample_efi(), ram_only=True)
        ambiguous = source.copy()
        ambiguous[600:600+len(live.LIVE_MARKER)] = live.LIVE_MARKER
        for ram_only in (False, True):
            with self.assertRaises(ValueError):
                live.verify_loader(ambiguous, ram_only=ram_only)
        with self.assertRaises(ValueError):
            live.Layout(4, ram_only=True)
        volume = live.Layout(0, ram_only=True)
        with tempfile.TemporaryFile() as f:
            live.write_image(f, source, 0, ram_only=True)
            self.assertEqual(f.tell() <= volume.disk_sectors * 512, True)
            f.seek(0, 2)
            self.assertEqual(f.tell(), volume.disk_sectors * 512)
            f.seek((live.ESP_START + volume.data) * 512)
            root = f.read(512)
            self.assertEqual(root[32:43], b"EFI        ")
            self.assertEqual(root[64:75], b"README  TXT")
            self.assertEqual(root[96:128], bytes(32))
            self.assertNotIn(b"ORBITA  DAT", root)
            f.seek((live.ESP_START + volume.data + 3) * 512)
            self.assertEqual(f.read(len(live.RAM_ONLY_README)), live.RAM_ONLY_README)
            f.seek((live.ESP_START + volume.data + 4) * 512)
            self.assertEqual(f.read(len(source)), source)
            f.seek((live.ESP_START + live.RESERVED) * 512)
            fat = f.read(volume.fat_sectors * 512)
            last_loader = 5 + (len(source) + 511) // 512
            self.assertEqual(struct.unpack_from("<I", fat, last_loader*4)[0], live.EOC)
            self.assertEqual(struct.unpack_from("<I", fat, (last_loader+1)*4)[0], 0)

    def test_profile_sizes_keep_fat_coverage_and_old_geometry(self):
        for mib in (4, 31, 127, 128, 129, 255, 256, 512, 1024):
            v = live.Layout(mib)
            self.assertEqual(v.profile_bytes, mib * 1024 * 1024)
            self.assertGreaterEqual(v.clusters, 65525)
            self.assertGreaterEqual(v.fat_sectors * 128, v.clusters + 2)
            self.assertGreaterEqual((v.clusters - 4) * v.cluster_bytes, v.profile_bytes + v.loader_capacity)
            self.assertEqual(v.profile_bytes % v.cluster_bytes, 0)
            # Filesystem checks for a 1 GiB profile read as many profile
            # FAT entries as for an existing 128 MiB installation.
            self.assertLessEqual(v.profile_bytes // v.cluster_bytes, 262144)
        self.assertEqual(live.Layout(128).spc, 1)
        self.assertEqual(live.Layout(128).esp_sectors, 393216)
        for size in (0, 3, 4.5, 1025):
            with self.assertRaises(ValueError):
                live.Layout(size)

    def test_larger_efi_expands_the_esp_only_above_the_old_limit(self):
        for size in (0, 4, 120, 121, 127, 128, 129, 248, 249, 256, 511, 1017, 1024):
            with self.subTest(mib=size):
                def layout(n):
                    return live.Layout(size, ram_only=not size, loader_bytes=n)
                old = layout(live.STANDARD_LOADER)
                self.assertEqual(vars(layout(0)), vars(old))
                v = layout(live.MAX_LOADER)
                self.assertEqual(vars(layout(live.STANDARD_LOADER + 1)), vars(v))
                self.assertEqual((v.disk_sectors - old.disk_sectors) * live.S, 8 * live.MIB)
                self.assertEqual(v.profile_bytes, size * live.MIB)
                self.assertGreaterEqual(v.clusters, 65525)
                self.assertGreaterEqual(v.fat_sectors * 128, v.clusters + 2)
                self.assertGreaterEqual((v.clusters - 4) * v.cluster_bytes,
                                        v.profile_bytes + live.MAX_LOADER)
                self.assertEqual(v.profile_bytes % v.cluster_bytes, 0)
                self.assertLessEqual(v.profile_bytes // v.cluster_bytes, 262144)
        for size in (-1, True, 4.5, live.MAX_LOADER + 1):
            with self.assertRaises(ValueError):
                live.Layout(128, loader_bytes=size)

    def test_full_size_efi_and_profile_have_disjoint_chains(self):
        fixture = runpy.run_path(str(Path(__file__).with_name("live-profile-fixture.py")))
        source = sample_efi()
        source.extend(bytes(live.MAX_LOADER - len(source)))
        source[-4:] = b"tail"
        v = live.Layout(128, loader_bytes=len(source))
        data = (live.ESP_START + v.data) * live.S
        with tempfile.TemporaryDirectory() as tmp:
            image = Path(tmp) / "stick.img"
            with image.open("wb") as stream:
                live.write_image(stream, source, 128)
            first, length, _ = fixture["profile_extent"](image)
            self.assertEqual(first, data + 4 * v.cluster_bytes + len(source))
            self.assertEqual(length, v.profile_bytes)
            with image.open("r+b") as stream:
                stream.seek(first - 4)
                self.assertEqual(stream.read(20), b"tailORBITA-PERSIST-1")
                stream.seek((live.ESP_START + live.RESERVED) * live.S +
                            4 * (5 + len(source) // v.cluster_bytes))
                self.assertEqual(struct.unpack("<I", stream.read(4))[0], live.EOC)
                for pos in (data + 96 + 26, data + 96 + 28,
                            data + 2 * v.cluster_bytes + 64 + 31):
                    stream.seek(pos)
                    original = stream.read(1)
                    stream.seek(pos)
                    stream.write(bytes([original[0] ^ 1]))
                    stream.flush()
                    with self.assertRaises(ValueError):
                        fixture["profile_extent"](image)
                    stream.seek(pos)
                    stream.write(original)

    def test_legacy_128_mib_layout(self):
        source = sample_efi()
        b = self.image(source, 128)
        volume = live.Layout(128)
        first = (live.ESP_START + volume.data) * 512
        self.assertEqual(b[first + 2*512 + 64:first + 2*512 + 75], b"BOOTX64 EFI")
        self.assertEqual(b[first + 4*512:first + 4*512 + len(source)], source)
        self.assertEqual(struct.unpack_from("<I", b, first + 96 + 28)[0], 128 * 1024 * 1024)

    def test_large_profile_fixture_checks_content_crc_and_exact_write_boundaries(self):
        fixture = runpy.run_path(str(Path(__file__).with_name("live-profile-fixture.py")))
        qemu = runpy.run_path(str(Path(__file__).with_name("qemu-live-compiler.py")))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            original, stick = root / "reference.img", root / "stick.img"
            for path in (original, stick):
                with path.open("xb") as out:
                    live.write_image(out, sample_efi(), 4)
            first, length, marker = fixture["profile_extent"](stick)
            body = b"ORBTREE1" + struct.pack("<II", 0, 0xffffffff)
            head = struct.pack("<8sQII16s", b"ORBSNAP1", 1, len(body), zlib.crc32(body), marker)
            with stick.open("r+b") as image:
                image.seek(first + 512)
                image.write((head + struct.pack("<I", zlib.crc32(head))).ljust(512, bytes(1)))
                image.write(body)
            with self.assertRaises(ValueError):
                fixture["seed_test_files"](root, 2)
            self.assertEqual(fixture["seed_test_files"](root, 1), 2)
            self.assertEqual(fixture["check_test_files"](stick, 1, 2), 2)
            qemu["verify_profile_bounds"](original, stick)
            with stick.open("r+b") as image:
                image.seek(first + length // 2 + 1024)
                previous = image.read(1)
                image.seek(-1, 1)
                image.write(bytes([previous[0] ^ 1]))
                image.seek(first + length - 1)
                image.write(b"X")
            with self.assertRaisesRegex(ValueError, "checksum"):
                fixture["check_test_files"](stick, 1, 2)
            with self.assertRaisesRegex(AssertionError, "modified bytes outside profile"):
                qemu["verify_profile_bounds"](original, stick)

    def test_guest_write_report_matches_qmp_and_sector_padding(self):
        qemu = runpy.run_path(str(Path(__file__).with_name("qemu-live-compiler.py")))
        verify = qemu["verify_written"]
        line = "usb: saved generation=2 clean used=33281 capacity=200000 reused=32768 save_ms=7.5"
        self.assertEqual(verify(line, 1536), (line, 32768))
        for report, actual in [(line, 1024), (line, 2048), (line.replace("32768", "512"), 33792),
                               (line.replace("saved", "saving"), 1536)]:
            with self.assertRaises(AssertionError):
                verify(report, actual)
        self.assertFalse(qemu["started"]("BdsDxe: loading Boot0001"))
        self.assertTrue(qemu["started"]("Orbita OS: UEFI entry reached"))
        with self.assertRaisesRegex(RuntimeError, "firmware did not enter"):
            qemu["started"]("BdsDxe: failed to load Boot0001\nUEFI Interactive Shell")

    def test_native_sample_serial_requires_a_single_successful_process(self):
        helper = runpy.run_path(str(Path(__file__).with_name("qemu-live-compiler.py")))
        check = helper["sample_result"]
        for sample in helper["SAMPLES"]:
            _, system, code, kind, size, message = sample
            release = (f"native: {system} ring3 pid=4 calls=3 exit={code} "
                       "load_ms=2 run_ms=0 peak_threads=1 unknown=0\n")
            debug = (f"packages: read on demand bytes={size} cluster=3\n"
                     f"native: {kind} console bytes={size} regions=2\n" + release
                     + f"native: {kind} streams stdout={len(message)} stderr=0\n")
            self.assertEqual(check(release, sample)["exit"], code)
            self.assertNotIn("stdout_bytes", check(release, sample))
            self.assertEqual(check(debug, sample)["stdout_bytes"], len(message))
            for bad in ("", release * 2, release.replace("unknown=0", "unknown=1"),
                        release.replace(f"exit={code}", "exit=0"), debug.replace(kind, "other"),
                        debug.replace("stderr=0", "stderr=1"), debug.replace("on demand", "preloaded"),
                        "packages: read on demand bytes=2048 cluster=3\n" + release,
                        "compat offloaded\n" + release):
                with self.assertRaises(ValueError):
                    check(bad, sample)

    def test_exercise_reports_firmware_failure_before_querying_devices(self):
        qemu = runpy.run_path(str(Path(__file__).with_name("qemu-live-compiler.py")))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            serial = root / "serial.log"
            serial.write_text("BdsDxe: failed to load Boot0001\nUEFI Interactive Shell", encoding="ascii")
            with self.assertRaisesRegex(RuntimeError, "firmware did not enter"):
                qemu["exercise"](None, serial, root, phase=7, large_mib=108)

    def test_qmp_counts_every_guard_device_and_excludes_live_usb(self):
        qemu = runpy.run_path(str(Path(__file__).with_name("qemu-live-compiler.py")))
        fields = ("rd_bytes", "wr_bytes", "rd_operations", "wr_operations", "flush_operations")
        devices = ["sata", "nv", "vblk", "live"]
        class Qmp:
            def call(self, command):
                assert command == "query-blockstats"
                return [{"device": name, "stats": dict(zip(fields, range(i, i + 5)))}
                        for i, name in enumerate(devices)]
        self.assertEqual(qemu["internal_stats"](Qmp()),
                         {name: tuple(range(i, i + 5)) for i, name in enumerate(devices[:3])})
        self.assertEqual(qemu["live_writes"](Qmp()), 4)
        devices.remove("vblk")
        with self.assertRaisesRegex(RuntimeError, "expected all guard disks"):
            qemu["internal_stats"](Qmp())

    def test_archive_contains_only_current_live_files(self):
        build = runpy.run_path(str(Path(__file__).with_name("build-live.py")))
        with tempfile.TemporaryDirectory(dir=build["ROOT"]) as work:
            folder = Path(work) / "Live"
            folder.mkdir()
            (folder / "unrelated").write_bytes(b"user")
            source = Path(work) / "sample.efi"
            source.write_bytes(sample_efi())
            build["publish"](source, folder)
            with zipfile.ZipFile(Path(work) / "Orbita-Live-USB.zip") as bundle:
                self.assertEqual(set(bundle.namelist()), {"BOOTX64.EFI", "BOOTX64.sha256",
                    "Orbita-USB.ps1", "Orbita-UsbTarget.ps1", "live-usb.md", "SHA256SUMS", "Orbita-Live-x86_64.img"})
                self.assertEqual(bundle.read("BOOTX64.EFI"), source.read_bytes())
                self.assertEqual(bundle.read("BOOTX64.sha256").decode(), hashlib.sha256(sample_efi()).hexdigest())
                with bundle.open("Orbita-Live-x86_64.img") as image:
                    self.assertEqual(hashlib.file_digest(image, "sha256").hexdigest(),
                                     bundle.read("SHA256SUMS").decode().split()[0])
            self.assertEqual((folder / "unrelated").read_bytes(), b"user")

    def test_sample_archive_has_instructions_without_host_executables(self):
        build = runpy.run_path(str(Path(__file__).with_name("build-live.py")))
        with tempfile.TemporaryDirectory(dir=build["ROOT"]) as work:
            tmp = Path(work)
            folder = tmp / "Live-Samples"
            loader = tmp / "sample.efi"
            loader.write_bytes(sample_efi())
            build["publish"](loader, folder, 4, native_samples=True)
            self.assertFalse((tmp / "Orbita-Live-USB.zip").exists())
            with zipfile.ZipFile(tmp / "Orbita-Live-USB-Samples.zip") as bundle:
                self.assertFalse(any(n.lower().endswith((".exe", ".orbimg")) for n in bundle.namelist()))
                guide = bundle.read("Native-Samples.md").decode("utf-8")
                self.assertIn("/pkg/hello.exe", guide)
                self.assertIn("/pkg/hello.orbimg", guide)
                self.assertEqual(bundle.read("BOOTX64.EFI"), loader.read_bytes())

    def test_live_kit_does_not_replace_default_archive(self):
        build = runpy.run_path(str(Path(__file__).with_name("build-live.py")))
        with tempfile.TemporaryDirectory(dir=build["ROOT"]) as work:
            folder = Path(work) / "Live-Test"
            source = Path(work) / "sample.efi"
            source.write_bytes(sample_efi())
            build["publish"](source, folder, 4, test_kit=True)
            self.assertFalse((Path(work) / "Orbita-Live-USB.zip").exists())
            with zipfile.ZipFile(Path(work) / "Orbita-Live-USB-Test.zip") as archive:
                self.assertEqual(archive.read("Start.md"),
                                 (build["ROOT"] / "assets/test-kit/Старт.md").read_bytes())

    def test_large_embedded_packages_still_fit_the_esp(self):
        source = sample_efi() + bytes(17 * 1024 * 1024)
        live.verify_loader(source)
        self.assertLess(live.MAX_LOADER + 4 * live.S, live.CLUSTERS * live.S)
        with self.assertRaises(ValueError):
            live.verify_loader(source + bytes(live.MAX_LOADER - len(source) + 1))

    def test_standard_kernel_is_rejected(self):
        d = sample_efi()
        d[300] = 0
        with self.assertRaisesRegex(ValueError, "disk-isolated"):
            live.verify_loader(d)

    def test_gpt_crc_and_mirror(self):
        b = self.image(sample_efi())
        self.assertEqual(b[510:512], b"\x55\xaa")
        self.assertEqual(b[450], 0xEE)
        for lba, copy in ((1, 2), (live.DISK_SECTORS - 1, live.DISK_SECTORS - 33)):
            header = bytearray(b[lba*512:lba*512+92])
            self.assertEqual(header[:8], b"EFI PART")
            crc, = struct.unpack_from("<I", header, 16)
            header[16:20] = b"\0" * 4
            self.assertEqual(crc, zlib.crc32(header))
            table = b[copy*512:(copy+32)*512]
            self.assertEqual(struct.unpack_from("<I", header, 88)[0], zlib.crc32(table))
            self.assertEqual(table[:16], live.ESP_GUID.bytes_le)

    def test_contiguous_fat_loader_matches_source(self):
        source = sample_efi()
        b = self.image(source)
        f1 = (live.ESP_START + live.RESERVED) * 512
        fs = live.FAT_SECTORS * 512
        self.assertEqual(b[f1:f1+fs], b[f1+fs:f1+2*fs])
        base = (live.ESP_START + live.DATA) * 512
        cluster = live.DEFAULT.cluster_bytes
        self.assertEqual(b[live.ESP_START * 512 + 13], live.DEFAULT.spc)
        self.assertEqual(b[base+2*cluster+64:base+2*cluster+75], b"BOOTX64 EFI")
        self.assertEqual(list(struct.unpack_from("<II", b, f1+6*4)), [7, live.EOC])
        self.assertEqual(b[base+4*cluster:base+4*cluster+len(source)], source)
        entry = b[base+96:base+128]
        self.assertEqual(entry[:11], b"ORBITA  DAT")
        first = (struct.unpack_from("<H", entry, 20)[0] << 16) | struct.unpack_from("<H", entry, 26)[0]
        offset = base + (first-2)*cluster
        size = struct.unpack_from("<I",entry,28)[0]
        self.assertEqual(size, live.PROFILE_BYTES)
        self.assertEqual(b[offset:offset+16], b"ORBITA-PERSIST-1")
        self.assertEqual(struct.unpack_from("<II",b,offset+32), (size, size ^ 0xffffffff))
        self.assertEqual(struct.unpack_from("<I",b,f1+(first+size//cluster-1)*4)[0],live.EOC)
        self.assertLessEqual(offset+size,(live.ESP_START+live.ESP_SECTORS)*512)


if __name__ == "__main__":
    unittest.main()
