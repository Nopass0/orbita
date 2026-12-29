"""Offline controls for the original-file folder test. Logs are synthetic."""
from pathlib import Path
import runpy
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
DRIVER = runpy.run_path(str(HERE / "qemu-source-folder.py"))
WINDOW = runpy.run_path(str(HERE / "test_source_window.py"))
FOLDER = runpy.run_path(str(HERE / "test_wayland_folder.py"))
READER = WINDOW["READER"].replace("bytes=31328", "bytes=36296").replace("bytes=981", "bytes=781")
ADMIT = WINDOW["ADMIT"].replace("pid=2", "pid=5")
DISK = WINDOW["DISK"].replace("pid=2", "pid=5")
FRAME = "source-window: frame_us=17000\n"
FIRST = "linux: Wayland peer snapshots first commits=1\n"
STOP = "linux: Wayland peer snapshots stop commits=3\n"


def trace(mode="close", renderer=False):
    log = FOLDER["CLOSED" if mode == "close" else "REVOKED"].replace("\r\n", "\n")
    log = log.replace("linux: Wayland mapped", READER + ADMIT + DISK + "linux: Wayland mapped")
    log = log.replace("linux: Wayland view presented", FRAME + "linux: Wayland view presented")
    if renderer:
        log = log.replace("desktop: native", FIRST + "desktop: native")
        if mode == "close":
            log = log.replace("desktop job", STOP + "desktop job")
    return log


def check(log, mode="close", *, renderer=False, batched=True):
    return DRIVER["metrics"](log, mode=mode, cpus=2, renderer=renderer, embedded=True,
                             reader_profile="both", batched=batched)


class SourceFolder(unittest.TestCase):
    def test_both_lifetimes_and_renderer_shape(self):
        for mode, exit_code in (("close", 0), ("revoke", 125)):
            for renderer in (False, True):
                log = trace(mode, renderer)
                result = check(log.replace("\n", "\r\n"), mode, renderer=renderer)
                self.assertEqual((result["mode"], result["exit"], result["renderer"]), (mode, exit_code, renderer))
                self.assertEqual((result["pid"], result["reader_pid"]), (5, 1))
                self.assertEqual(result["reader_input_bytes"], 1629)
                self.assertEqual(result["metadata_bytes"], 781)
                self.assertEqual(result["source_to_frame_us"], 16000)
                self.assertEqual(result["system_requests"], 11)
                plain = check(log.replace(DISK, ""), mode, renderer=renderer, batched=False)
                self.assertNotIn("system_requests", plain)
                with self.assertRaises(ValueError):
                    check(log, mode, renderer=not renderer)

    def test_requires_the_folder_file_and_its_own_reader_and_verified_job(self):
        log = trace()
        self.assertEqual(check(log)["program"], "orb-folder")
        for marker in (READER + ADMIT + DISK + FRAME).splitlines(keepends=True):
            for replacement in ("", marker * 2):
                with self.subTest(marker=marker), self.assertRaises(ValueError):
                    check(log.replace(marker, replacement))
        for bad in (
            log.replace(READER, WINDOW["READER"]), log.replace("bytes=781", "bytes=981"),
            log.replace("calls=7", "calls=9"), log.replace("opened_us=2800", "opened_us=1000"),
            log.replace(ADMIT + DISK, WINDOW["ADMIT"] + WINDOW["DISK"]),
            log.replace("header_bytes=848", "header_bytes=792"),
            log.replace("frame_us=17000", "frame_us=3000"),
            log.replace("name=orb-folder", "name=weston-simple-shm"),
            log.replace("slices=134", "slices=3"), log.replace("started_cpus=2", "started_cpus=1"),
            log.replace("network=offline", "network=tcp"), log.replace("sdk_pages=0", "sdk_pages=1"),
            log.replace("releases=3", "releases=1"), log.replace("after pointer input", "after timeout"),
            log.replace(FRAME, "") + FRAME, log.replace(READER, "") + READER,
            log + "desktop: files source queued pid=5 request_us=10\n",
            log + "packages: read on demand bytes=2381984 cluster=3\n",
            log + "linux: Wayland file bytes=2381984\n", log + "PANIC:\n", trace("revoke"),
            FOLDER["CLOSED"], WINDOW["TRACE"],
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                check(bad)

    def test_revoked_job_cannot_exit_normally_or_publish_a_clean_stop(self):
        revoked = trace("revoke")
        for log in (trace(), revoked.replace("exit=125", "exit=0"), revoked + FOLDER["STOP"],
                    revoked.replace("pid=5 ap_ticks", "pid=1 ap_ticks")):
            with self.assertRaises(ValueError):
                check(log, "revoke")

    def test_persisted_data_is_scoped_to_the_original_grant(self):
        for mode, saved in (("close", "grant"), ("revoke", "prior")):
            contents = {"orb-folder": b"original", "outer": b"private",
                        saved + "/seed": b"fromshell", saved + "/turns": b"opened\nappended\nsaved\n"}
            if mode == "revoke":
                contents["grant/turns"] = b"fresh"

            def verify(name, expected):
                self.assertEqual(contents.pop(name), expected)

            DRIVER["verify_final"](verify, mode, b"original")
            self.assertFalse(contents)

    def test_unapproved_source_issues_no_seed(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp)
            client = path / "fake"
            client.write_bytes(bytes(DRIVER["CLIENT"][0]))
            with self.assertRaises(ValueError):
                DRIVER["fixture"](path, client, client)
            self.assertEqual(list(path.iterdir()), [client])


if __name__ == "__main__":
    unittest.main()
