"""Offline controls for the source-window driver. All records here are synthetic."""
from pathlib import Path
import re
import runpy
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
API = runpy.run_path(str(HERE / "qemu-source-window.py"))
BOOT = "Orbita OS: UEFI entry reached\n"
LOAD = "desktop: load wayland pid=2 mapping+image=1ms sdk_pages=0\n"
READER = """native: Linux ring3 pid=1 calls=7 exit=0 load_ms=1 run_ms=1 peak_threads=1 unknown=0
native: console entry pid=1 reader=true prepare_us=800 entering_us=2200
source-root: pid=1 tables=3 supervisor_2m=8
native: source reader_pid=1 bytes=31328 header_bytes=848 regions=4 begin_us=1000 access_us=100 reader_open_us=300 reader_run_us=1100 check_us=200 ready_us=2700
source-extra: pid=1 bytes=981
source-stack: pid=1 committed_bytes=8192 initial_bytes=240 free_bytes=7952
source-code: pid=1 sparse_rx_bytes=4096
source-reader: pid=1 embedded_bytes=3934
"""
ADMIT = "source-window: pid=2 system_bytes=2345560 opened_us=2800 verified_us=4700\n"
DISK = "source-disk: pid=2 requests=11 sectors=4656 callback_bytes=1806336\n"
REFUSE = "source-window: rejected stage=admission opened_us=2800 refused_us=4600\n"
DISPLAY = """linux: Wayland mapped private root sdk=0 network=offline name=weston-simple-shm elapsed_ms=3
linux: Wayland desktop decorations negotiated
source-window: frame_us=17000
linux: Wayland view presented 960x600 elapsed_ms=12
desktop: native window opened wayland pid=2 mount_ms=13
linux: Wayland stop elapsed_ms=430 calls=108 timers=8 enosys=0 clients=1 protocol_errors=0 frames=4 releases=0 notices=0 last=none
linux: Wayland keyboard stop strokes=1
desktop job wayland exit=0 slices=9 pid=2 ap_ticks=0 ap_calls=0
"""
TRACE = BOOT + LOAD + READER + ADMIT + DISK + DISPLAY


def check(log=TRACE, *, mode="normal", batched=True, changed=.0712):
    return API["metrics"](log, mode=mode, embedded=True, reader_profile="both", batched=batched, changed=changed)


class SourceWindow(unittest.TestCase):
    def test_single_cold_command_to_first_client_pixels_and_escape(self):
        result = check(TRACE.replace("\n", "\r\n"))
        self.assertTrue(result["first_command"])
        self.assertEqual(result["reader_input_bytes"], 1829)
        self.assertEqual(result["system_read_verify_us"], 1900)
        self.assertEqual(result["source_to_frame_us"], 16000)
        self.assertEqual(result["verified_to_frame_us"], 12300)
        self.assertEqual(result["window"]["pid"], 2)
        self.assertEqual(result["escape_strokes"], 1)
        self.assertEqual(result["system_requests"], 11)
        self.assertNotIn("system_requests", check(TRACE.replace(DISK, ""), batched=False))

    def test_real_files_gesture_bound_to_the_source_pid_and_frame(self):
        launch = "desktop: files source queued pid=2 request_us=900\n"
        trace = TRACE.replace(DISPLAY, launch + DISPLAY)

        def files(log, mode="normal"):
            return API["metrics"](log, mode=mode, embedded=True, reader_profile="both",
                                  batched=mode == "normal", changed=.0712 if mode == "normal" else 0,
                                  files_gesture=True)

        ok = files(trace.replace("\n", "\r\n"))
        self.assertEqual((ok["launch_via"], ok["activation_to_source_us"]), ("files", 100))
        self.assertEqual(ok["activation_to_frame_us"], 16100)
        with self.assertRaises(ValueError):
            check(trace)
        for bad in (TRACE, trace + launch, trace + "desktop: builtin terminal opened window=5\n",
                    trace + "shell-clock: foreground\n", trace.replace("request_us=900", "request_us=1001"),
                    trace.replace("queued pid=2", "queued pid=3"),
                    trace.replace("queued pid=2", "access pid=0"),
                    BOOT + launch + TRACE[len(BOOT):], TRACE + launch):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                files(bad)
        denied = "desktop: files source access pid=0 request_us=901\n"
        refused = denied.replace("access", "unavailable")
        self.assertTrue(files(BOOT + denied, "noexec")["rejected_before_reader"])
        for mode in ("bad-ffi", "bad-wayland"):
            self.assertTrue(files(BOOT + REFUSE + READER + refused, mode)["rejected_at_admission"])
            for wrong in (denied, launch, "", refused * 2):
                with self.assertRaises(ValueError):
                    files(BOOT + REFUSE + READER + wrong, mode)
        for wrong in (refused, denied + READER, denied + DISPLAY, "", denied * 2):
            with self.assertRaises(ValueError):
                files(BOOT + wrong, "noexec")

    def test_double_click_requires_one_visible_selected_file(self):
        pixels = bytearray(1920 * 1080 * 3)
        shot = (1920, 1080, pixels)
        select = API["selected_tile"]
        for invalid in (shot, (1080, 1920, pixels), (1920, 1080, b"")):
            with self.assertRaises(ValueError):
                select(invalid)
        for x in (760, 1018):
            for y in range(490, 590):
                for col in (x - 45, x + 45):
                    i = (1920 * y + col) * 3
                    pixels[i:i + 3] = bytes([32, 48, 81])
            if x == 760:
                self.assertEqual(select(shot), (760, 540))
                for height in (5, 80):
                    for y in range(320, 320 + height):
                        for col in (x - 45, x + 45):
                            i = (1920 * y + col) * 3
                            pixels[i:i + 3] = bytes([32, 48, 81])
                    if height == 5:
                        self.assertEqual(select(shot), (760, 540))
                    else:
                        with self.assertRaises(ValueError):
                            select(shot)
                pixels[320 * 1920 * 3:400 * 1920 * 3] = bytes(80 * 1920 * 3)
        with self.assertRaises(ValueError):
            select(shot)

    def test_missing_duplicated_or_disordered_markers_never_count_as_activity(self):
        for marker in TRACE.splitlines(keepends=True):
            for copy in ["", marker * 2]:
                with self.subTest(marker=marker, copies=len(copy)), self.assertRaises(ValueError):
                    check(TRACE.replace(marker, copy))
        for rejected in (
            TRACE + "PANIC:\n", TRACE + "native: linked command pid=2\n",
            TRACE + "linux: Wayland file bytes=2377023\n", TRACE.replace(LOAD + READER, READER + ADMIT),
            BOOT + READER + ADMIT + DISK + LOAD + DISPLAY,
            TRACE.replace(ADMIT + DISK, DISK + ADMIT),
        ):
            with self.assertRaises(ValueError):
                check(rejected)

    def test_inconsistent_time_identity_checks_bytes_or_input_are_rejected(self):
        for original, wrong in [
            ("calls=7", "calls=9"), ("bytes=31328", "bytes=3934"), ("header_bytes=848", "header_bytes=792"),
            ("unknown=0", "unknown=1"), ("reader=true", "reader=false"), ("pid=2", "pid=1"),
            ("ready_us=2700", "ready_us=2701"), ("prepare_us=800", "prepare_us=801"),
            ("free_bytes=7952", "free_bytes=4000"), ("embedded_bytes=3934", "embedded_bytes=3334"),
            ("bytes=981", "bytes=646"), ("opened_us=2800", "opened_us=2500"),
            ("verified_us=4700", "verified_us=2000"), ("frame_us=17000", "frame_us=1699"),
            ("system_bytes=2345560", "system_bytes=2220792"), ("requests=11", "requests=9"),
            ("sectors=4656", "sectors=4407"), ("callback_bytes=1806336", "callback_bytes=0"),
            ("sdk_pages=0", "sdk_pages=1"), ("network=offline", "network=tcp"),
            ("enosys=0", "enosys=1"), ("protocol_errors=0", "protocol_errors=1"),
            ("strokes=1", "strokes=2"), ("frames=4", "frames=1"), ("job wayland exit=0", "job wayland exit=1"),
            ("source-window: pid=2", "source-window: pid=3"),
        ]:
            with self.subTest(original=original), self.assertRaises(ValueError):
                check(TRACE.replace(original, wrong))
        for value in [0, .012, 1.1, float("nan")]:
            with self.assertRaises(ValueError):
                check(changed=value)

    def test_reject_wrong_mode_before_reader_or_bad_dependency_before_queueing(self):
        def rejected(log, mode):
            return check(log, mode=mode, batched=False, changed=0)

        failure = BOOT + REFUSE + READER
        self.assertTrue(rejected(BOOT, "noexec")["rejected_before_reader"])
        for mode in ["bad-ffi", "bad-wayland"]:
            self.assertTrue(rejected(failure, mode)["rejected_at_admission"])
            for bad in (BOOT, failure + DISPLAY, failure + LOAD, failure + DISK, failure + REFUSE, TRACE):
                with self.assertRaises(ValueError):
                    rejected(bad, mode)
        for bad in (failure, TRACE, BOOT + READER, BOOT + ADMIT, BOOT + LOAD):
            with self.assertRaises(ValueError):
                rejected(bad, "noexec")

    def test_ffi_and_wayland_pins_match_the_native_mount(self):
        path = HERE.parent / "crates/orbita-linux-abi/src/store/linked/catalog.rs"
        entries = re.findall(r'library!\("([^"]+)", (\d+), 0x([0-9a-f]+), \[([^]]+)\]\)', path.read_text())
        self.assertEqual(len(entries), 15)
        for (name, size, needs, words), (_, _, expected, pin, _), mask in zip(
                entries[11:13], API["COMPONENTS"][-2:], [1, 0x1001], strict=True):
            digest = bytes(int(item, 16) for item in re.findall(r"0x([0-9a-f]{2})", words))
            self.assertEqual((int(size), digest.hex()), pin)
            self.assertEqual((name.encode(), int(needs, 16)), (expected, mask))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            program = root / "program"
            program.write_bytes(bytes(API["CLIENT"][0]))
            with self.assertRaises(ValueError):
                API["fixture"](root, program, program, "normal")
            self.assertFalse((root / "old").exists())


if __name__ == "__main__":
    unittest.main()
