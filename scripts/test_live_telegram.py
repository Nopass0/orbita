"""One optional, verified file on the same FAT as BOOTX64.EFI."""
import hashlib
import importlib.util
import runpy
import struct
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

if __package__:
    from . import native_v8
else:
    import native_v8

try:
    from .test_make_live_usb import sample_efi
except ImportError:
    from test_make_live_usb import sample_efi

spec = importlib.util.spec_from_file_location("live", Path(__file__).with_name("make-live-usb.py"))
live = importlib.util.module_from_spec(spec)
spec.loader.exec_module(live)


class LiveCommands(unittest.TestCase):
    def test_live_keeps_full_precision_only_when_telegram_was_available(self):
        app = runpy.run_path(str(Path(__file__).with_name("qemu-live-telegram.py")))
        runner = app["APP"]
        shared = app["LIVE"]["LIVE_MARKER"].decode("ascii") + " bundle(s) from embedded live image"

        def desktop(*args, timings, frame_events, medium, **kwargs):
            self.assertEqual(medium, {"device": "live"})
            timings["launch_to_visible"] = 1.235
            frame_events["launch_to_visible"] = dict(lower_ns=0, previous_end_ns=None,
                                                     accepted_start_ns=700_000, upper_ns=1_234_789)
            return "welcome"

        gui = dict(wait_for_gui_cycles=Mock(), type_console_text=Mock())
        for low in (False, True):
            marker = ("usb: Telegram skipped (requires a 640 MiB heap)" if low else
                      "usb: Telegram boot partition registered for on-demand reads "
                      "linux: Telegram launch source registered")
            run = Mock(side_effect=desktop)
            with self.subTest(low=low), patch.object(runpy, "run_path", return_value=gui), \
                    patch.dict(runner, desktop=run, native_measurements=Mock(return_value={"first_frame_ms": 7})), \
                    patch.dict(app["VM"], wait_for=Mock(return_value=shared + marker), read_serial=Mock(return_value="")), \
                    patch.dict(app["USB"], internal_stats=Mock(return_value={}), live_writes=Mock(return_value=0)):
                report = app["proof"](Mock(), Path("."), 30, False, low)
            self.assertEqual(run.call_count, int(not low))
            if low:
                self.assertNotIn("host_frame_bounds", report)
                self.assertFalse(report["timings_ms"])
            else:
                self.assertEqual(report["guest"]["first_frame_ms"], 7)
                self.assertEqual(report["timings_ms"]["launch_to_visible"], 1.235)
                event = report["host_frame_bounds"]["events"]["launch_to_visible"]
                self.assertEqual(event["upper_ns"], 1_234_789)

    def test_setup_reuses_the_unlocked_terminal_and_opens_one_in_demo(self):
        execute = runpy.run_path(str(Path(__file__).with_name("usb_commands.py")))["commands"]

        class Monitor:
            def __init__(self):
                self.actions = []

            def call(self, operation, **fields):
                if operation == "send-key":
                    self.actions.append(tuple(k["data"] for k in fields["keys"]))
                else:
                    self.actions.append(operation)

        for existing in (True, False):
            with self.subTest(existing=existing), tempfile.TemporaryDirectory() as tmp:
                out = Path(tmp)
                console = Monitor()
                lines = []
                gui = {"type_console_text": lambda line, _: lines.append(line),
                       "wait_for_gui_cycles": lambda *args, **kwargs: None}
                (out / "serial.log").write_text("no process logs")
                with self.assertRaises(ValueError):
                    execute(console, out, out / "serial.log", gui, terminal_open=existing)
                start = [] if existing else [("esc",), ("ctrl", "alt", "t")]
                self.assertEqual(console.actions, start + [("ret",), ("ret",), "screendump"])
                self.assertEqual(len(lines), 2)
                self.assertIn("xxd-win.orbimg", lines[0])
                self.assertIn("&& /pkg/hello.orbimg", lines[1])

    def test_release_honours_witness_order_and_never_accepts_debug_logs(self):
        commands = runpy.run_path(str(Path(__file__).with_name("usb_commands.py")))
        check = commands["check_release_commands"]
        boot = "Orbita OS: UEFI entry reached\r\n"
        win = "native: Windows ring3 pid=2 calls=19 exit=0 load_ms=9 run_ms=23 peak_threads=1 unknown=0\r\n"
        app = "desktop: native window opened calculator pid=6 mount_ms=152\r\n"
        valid = boot + win + app
        self.assertEqual(check(valid), {"xxd_win": 2, "calculator": 6})
        with self.assertRaises(ValueError):
            commands["check_commands"](valid)
        for log in (boot + app, boot + win, boot + app + win, valid + app,
                    valid + boot, valid + win, valid + "PANIC:", valid + "compat offloaded",
                    valid + "native: ORBIMG streams stdout=7 stderr=0",
                    valid.replace("unknown=0", "unknown=1"), valid.replace("exit=0", "exit=1"),
                    valid.replace("pid=6", "pid=2"), valid.replace("pid=2", "pid=0")):
            with self.subTest(log=log), self.assertRaises(ValueError):
                check(log)

    def test_release_compares_both_outputs_before_starting_calculator(self):
        commands = runpy.run_path(str(Path(__file__).with_name("usb_commands.py")))
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            serial = out / "serial.log"
            initial = "Orbita OS: UEFI entry reached\n"
            windows = "native: Windows ring3 pid=2 calls=19 exit=0 load_ms=8 run_ms=20 peak_threads=1 unknown=0\n"
            opened = "desktop: native window opened calculator pid=6 mount_ms=201\n"
            lines = []

            def enter(line, _):
                lines.append(line)
                with serial.open("a") as f:
                    if "xxd-win" in line:
                        f.write(windows)
                    if "bg calculator" in line:
                        f.write(opened)

            class Monitor:
                def call(self, *args, **kwargs):
                    pass

            gui = {"type_console_text": enter, "wait_for_gui_cycles": lambda *args, **kwargs: None}
            serial.write_text(initial)
            self.assertEqual(commands["commands"](Monitor(), out, serial, gui, release=True),
                             {"xxd_win": 2, "calculator": 6})
            self.assertIn("/pkg/xxd-win.orbimg -r -p | /pkg/xxd.orbimg -p", lines[0])
            self.assertIn("= 00ff4180001782 && /pkg/hello.orbimg > reply", lines[1])
            self.assertIn("cat reply | /pkg/xxd.orbimg -p > check", lines[2])
            self.assertEqual(lines[3], "test $(cat check) = 48656c6c6f2c20776f726c64210a && bg calculator")
            serial.write_text(initial + opened)
            with self.assertRaisesRegex(ValueError, "already open"):
                commands["commands"](Monitor(), out, serial, gui, release=True)

    def test_require_the_whole_pipeline_and_distinct_native_processes(self):
        check = runpy.run_path(str(Path(__file__).with_name("usb_commands.py")))["check_commands"]
        serial = """Orbita OS: UEFI entry reached
native: ORBIMG console bytes=28676 regions=8
native: Windows ring3 pid=8 calls=19 exit=0 load_ms=9 run_ms=23 peak_threads=1 unknown=0
native: ORBIMG streams stdout=7 stderr=0
native: ORBIMG command pid=9 bytes=2243608 sdk=0 network=offline exit=0 calls=36 timers=6 enosys=0 stdout=15 stderr=0 elapsed_ms=98
native: ORBIMG command pid=10 bytes=2246280 sdk=0 network=offline exit=0 calls=34 timers=8 enosys=0 stdout=14 stderr=0 elapsed_ms=88
"""
        self.assertEqual(check(serial.replace("\n", "\r\n")), [8, 9, 10])
        for old, new in (("pid=10", "pid=8"), ("pid=8", "pid=0"), ("stdout=7", "stdout=9"),
                         ("stdout=15", "stdout=14"), ("stderr=0", "stderr=1"), ("exit=0", "exit=1"),
                         ("enosys=0", "enosys=1"), ("Windows", "Linux"), ("offline", "online")):
            with self.subTest(old=old), self.assertRaises(ValueError):
                check(serial.replace(old, new))
        for bad in (serial.rsplit("\n", 2)[0], serial * 2, serial + "native: extra record",
                    serial + "app elf exited", serial + "compat offloaded"):
            with self.assertRaises(ValueError):
                check(bad)


class TelegramUsb(unittest.TestCase):
    def setUp(self):
        # Exercise a partial last SHA-256 block and a partial FAT cluster.
        data = bytes(range(256)) * 1026
        table = b"ORBRDY01" + len(data).to_bytes(8, "little") + bytes(32)
        table += b"".join(hashlib.sha256(data[i:i+262144]).digest() for i in range(0, len(data), 262144))
        self.volume = table + data
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.pin = root / "pin"
        self.pin.write_text(f"{len(data)} {hashlib.sha256(table).hexdigest()}\n", encoding="ascii")
        self.enterContext(patch.object(live, "TELEGRAM_PIN", self.pin))

    @staticmethod
    def loader(ram_only=False):
        data = sample_efi()
        if ram_only:
            data[300:300+len(live.LIVE_MARKER)] = bytes(len(live.LIVE_MARKER))
            data[300:300+len(live.RAM_ONLY_MARKER)] = live.RAM_ONLY_MARKER
        data[530:530+len(live.TELEGRAM_MARKER)] = live.TELEGRAM_MARKER
        return data

    def test_bad_header_block_count_and_trailing_data_rejected_before_output(self):
        cases = [self.volume[:-1], self.volume + b"x", self.volume[1:], b""]
        for offset in (0, 8, 24, 48, 113, -1):
            value = bytearray(self.volume)
            value[offset] ^= 1
            cases.append(value)
        with tempfile.TemporaryFile() as tmp:
            for data in cases:
                with self.assertRaises(ValueError):
                    live.write_image(tmp, self.loader(), 8, telegram=data)
            with self.assertRaises(ValueError):
                live.write_image(tmp, self.loader(), 8)
            with self.assertRaises(ValueError):
                live.write_image(tmp, sample_efi(), 8, telegram=self.volume)
            self.assertEqual(tmp.seek(0, 2), 0)

    def test_contiguous_files_have_independent_fat_chains_and_exact_bytes(self):
        for size in (0, 4, 128, 256, 1024):
            with self.subTest(mib=size), tempfile.TemporaryFile() as tmp:
                ram_only = size == 0
                loader = self.loader(ram_only)
                volume = live.Layout(size, ram_only=ram_only, desktop_bytes=len(self.volume))
                live.write_image(tmp, loader, size, ram_only=ram_only, telegram=self.volume)
                self.assertEqual(tmp.seek(0, 2), volume.disk_sectors * 512)
                def block(cluster, count=512):
                    tmp.seek((live.ESP_START + volume.data + (cluster-2)*volume.spc) * 512)
                    return tmp.read(count)
                def number(entry):
                    return (int.from_bytes(entry[20:22], "little") << 16) | int.from_bytes(entry[26:28], "little")
                tmp.seek((live.ESP_START + live.RESERVED) * 512)
                fat = tmp.read(volume.fat_sectors * 512)
                self.assertEqual(fat, tmp.read(len(fat)))
                def next_cluster(n):
                    return struct.unpack_from("<I", fat, n*4)[0]
                root = block(2)
                offset = 96 if ram_only else 128
                entry = root[offset:offset+32]
                first = number(entry)
                last = first + (len(self.volume)-1)//volume.cluster_bytes
                self.assertEqual(entry[:12], b"TELEGRAMORB\x21")
                self.assertEqual(int.from_bytes(entry[28:32], "little"), len(self.volume))
                self.assertEqual(block(first, len(self.volume)), self.volume)
                self.assertEqual(block(6, len(loader)), loader)
                self.assertEqual(next_cluster(first-1), live.EOC)
                for cluster in range(first, last):
                    self.assertEqual(next_cluster(cluster), cluster+1)
                self.assertEqual(next_cluster(last), live.EOC)
                self.assertEqual(next_cluster(last+1), 0)
                self.assertEqual(root[offset+32], 0)
                if ram_only:
                    self.assertNotIn(b"ORBITA  DAT", root)
                else:
                    profile = number(root[96:128])
                    self.assertEqual(next_cluster(profile-1), live.EOC)
                    self.assertEqual(block(profile, 16), b"ORBITA-PERSIST-1")
                    self.assertEqual(profile + volume.profile_bytes//volume.cluster_bytes, first)
                    self.assertEqual(next_cluster(first-2), first-1)

    def test_fixture_reads_actual_profile_extent_between_large_efi_and_telegram(self):
        fixture = runpy.run_path(str(Path(__file__).with_name("live-profile-fixture.py")))
        loader = self.loader(False)
        loader += bytes(live.STANDARD_LOADER + 1 - len(loader))
        with tempfile.TemporaryDirectory() as tmp:
            disk = Path(tmp) / "stick.img"
            with disk.open("wb") as stream:
                live.write_image(stream, loader, 128, telegram=self.volume)
            first, length, _ = fixture["profile_extent"](disk)
            self.assertEqual(length, 128 * live.MIB)
            with disk.open("rb") as stream:
                stream.seek(first + length)
                self.assertEqual(stream.read(len(self.volume)), self.volume)

    def test_room_for_boot_profile_and_largest_application(self):
        for size in (0, 4, 32, 127, 128, 255, 512, 1024):
            for extra in (1, 354961776, live.MAX_DESKTOP):
                for cap in (live.STANDARD_LOADER, live.MAX_LOADER):
                    v = live.Layout(size, ram_only=not size, desktop_bytes=extra, loader_bytes=cap)
                    self.assertGreaterEqual(v.clusters, 65525)
                    self.assertGreaterEqual(v.fat_sectors * 128, v.clusters + 2)
                    self.assertGreaterEqual((v.clusters-4) * v.cluster_bytes,
                                            v.profile_bytes + cap + extra + v.cluster_bytes)
                    self.assertEqual(v.profile_bytes % v.cluster_bytes, 0)
        for invalid in (-1, True, 1.5, live.MAX_DESKTOP + 1):
            with self.assertRaises(ValueError):
                live.Layout(4, desktop_bytes=invalid)

    def test_archive_has_its_own_name_and_never_uses_the_efi_only_utility(self):
        from zipfile import ZipFile
        build = runpy.run_path(str(Path(__file__).with_name("build-live.py")))
        publish = build["publish"]
        verify = build["live"]["verify_telegram"]
        with tempfile.TemporaryDirectory(dir=build["ROOT"]) as folder:
            dest = Path(folder)
            kernel = dest / "live.efi"
            kernel.write_bytes(self.loader())
            with patch.dict(verify.__globals__, {"TELEGRAM_PIN": self.pin}):
                publish(kernel, dest / "usb", 4, test_kit=True, telegram=self.volume)
            with ZipFile(dest / "Orbita-Live-USB-Test-Telegram.zip") as bundle:
                self.assertEqual(set(bundle.namelist()), {"Orbita-Live-x86_64.img", "SHA256SUMS",
                                                         "Start.md", "live-usb.md"})
                with bundle.open("Orbita-Live-x86_64.img") as stream:
                    digest = hashlib.file_digest(stream, "sha256").hexdigest()
                self.assertEqual(digest, bundle.read("SHA256SUMS").decode().split()[0])
            self.assertFalse((dest / "Orbita-Live-USB-Test.zip").exists())

    def test_live_builder_keeps_large_file_out_of_efi_and_passes_the_native_worker(self):
        main = runpy.run_path(str(Path(__file__).with_name("build-live.py")))["main"]
        with tempfile.TemporaryDirectory() as td:
            worker = Path(td).resolve() / "native.orbimg"
            worker.write_bytes(b"worker" + native_v8.browser_source() + b"\0")
            telegram = worker.with_name("source.tgz")
            telegram.write_bytes(b"local")
            argv = ["build-live.py", "--telegram-native", str(telegram), "--v8-native", str(worker)]
            def build(args, **kw):
                if "prepare-telegram" in args:
                    self.assertEqual(args[-2], telegram)
                    args[-1].write_bytes(self.volume)
            with (patch("sys.argv", argv), patch("os.chdir"),
                  patch("subprocess.run", side_effect=build) as run,
                  patch.dict(main.__globals__) as env):
                from unittest.mock import Mock
                env["publish"] = publish = Mock()
                env["check_v8"] = audit = Mock()
                main()
            audit.assert_called_once_with(publish.call_args.args[0])
            pack, export, kernel = run.call_args_list
            self.assertEqual(pack.args[0][-3:], ["pack-all", "--v8-browser", worker])
            self.assertEqual(export.args[0][-3], "prepare-telegram")
            self.assertIn("live-telegram", kernel.args[0][kernel.args[0].index("--features")+1].split(","))
            embedded = Path(kernel.kwargs["env"]["ORBITA_LIVE_PACKAGES"])
            self.assertEqual(embedded.name, "orbita-v8-browser-pkg.img")
            self.assertEqual(publish.call_args.kwargs["telegram"], self.volume)
            self.assertEqual(publish.call_args.args[1].name, "Orbita-Live-Telegram")


if __name__ == "__main__":
    unittest.main()
