"""Validate the GUI guest test inputs and frame checks offline."""
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

HERE = Path(__file__).parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    window = runpy.run_path(str(HERE / "qemu-compat-window.py"))


class WindowFixture(unittest.TestCase):
    def test_window_document_requires_the_real_tail_and_unchanged_inputs(self):
        from hashlib import sha256

        program = b"MZ static test data"
        digest = sha256(program).hexdigest()
        document, reply = window["document_data"](digest)
        self.assertEqual(document[:19], b"Orbita-" + digest[16:28].encode("ascii"))
        self.assertEqual(document[19:32], b"-" + digest[28:40].encode("ascii"))
        self.assertEqual(document[16384:], b"-APPROVED-" + digest[:16].encode("ascii"))
        self.assertEqual(document[:32] + document[16384:], reply)
        self.assertNotIn(reply, document)
        self.assertNotIn(reply, program)
        self.assertNotEqual(reply, window["document_data"](sha256(program + b"x").hexdigest())[1])
        files = {"drop/source.txt": document, "drop/unshared.txt": window["HIDDEN"],
                 "approved": reply, "viewer.exe": program}
        check = window["check_document_files"]
        with patch("builtins.print"):
            check(files.__getitem__, digest)
        for name in files:
            changed = {**files, name: files[name][:-1] + b"!"}
            with self.subTest(name=name), self.assertRaises(RuntimeError):
                check(changed.__getitem__, digest)

        for offset in (0, 18, 19, 31, 32, len(reply) - 1):
            altered = reply[:offset] + b"!" + reply[offset + 1:]
            with self.subTest(offset=offset), self.assertRaisesRegex(RuntimeError, "header and tail"):
                check({**files, "approved": altered}.__getitem__, digest)

    def test_document_continuation_requires_both_readers_and_one_process(self):
        check = window["check_document_calls"]
        pending = "native: Windows dialog parked pid=7 calls=43 saved_bytes=4096\r\n"
        resumed = "native: Windows dialog resumed pid=7 calls=43\r\n"
        done = "native: Windows ring3 pid=7 calls=52 exit=0 load_ms=1 run_ms=2 unknown=0\r\n"
        check(pending, pending=True)
        check(pending + resumed + done, pending=False)
        for wrong in (
            pending.replace("43", "39") + resumed.replace("43", "39") + done,
            pending + resumed + done.replace("52", "44"),
            pending + resumed.replace("pid=7", "pid=8") + done,
            pending + resumed + done.replace("exit=0", "exit=24"),
            pending + resumed + done.replace("unknown=0", "unknown=1"),
        ):
            with self.subTest(log=wrong), self.assertRaises(RuntimeError):
                check(wrong, pending=False)

    def test_utf8_document_uses_the_exact_name_and_never_copies_a_cancelled_answer(self):
        from hashlib import sha256

        program = b"MZ UTF-8 fixture"
        digest = sha256(program).hexdigest()
        document, reply = window["document_data"](digest)
        inputs = {"drop/data Отчёт.txt": document, "drop/unshared.txt": window["HIDDEN"],
                  "viewer.exe": program}
        check = window["check_document_files"]
        with patch("builtins.print"):
            check(inputs.__getitem__, digest, utf8=True, cancel=True)
            check({**inputs, "approved": reply}.__getitem__, digest, utf8=True)
        for name in inputs:
            changed = {**inputs, name: inputs[name] + b"!"}
            with self.subTest(name=name), self.assertRaises(RuntimeError):
                check(changed.__getitem__, digest, utf8=True, cancel=True)
        with self.assertRaises(KeyError):
            check(inputs.__getitem__, digest, utf8=True)
        with self.assertRaises(KeyError):
            check(inputs.__getitem__, digest, cancel=True)

    def test_utf8_document_tracks_both_return_paths_and_needs_the_original_argv(self):
        check = window["check_document_calls"]
        history = window["check_files_history"]
        prompt = "native: Windows dialog parked pid=1 calls=45 saved_bytes=8192\r\n"
        reply = "native: Windows dialog resumed pid=1 calls=45\r\n"
        complete = "native: Windows ring3 pid=1 calls=56 exit=0 load_ms=1 run_ms=2 unknown=0\r\n"
        terminal = "desktop: builtin terminal opened window=3\r\n"
        for cancel in [True, False]:
            done = complete.replace("56 exit=0", "50 exit=2") if cancel else complete
            check(prompt, pending=True, utf8=True, cancel=cancel)
            check(prompt + reply + done, pending=False, utf8=True, cancel=cancel)
            history(prompt + reply + done + ("" if cancel else terminal),
                    copied=not cancel, utf8=True, cancel=cancel)
            for log in (prompt.replace("45", "43") + reply + done,
                        prompt + reply.replace("45", "43") + done,
                        prompt + reply + done.replace("calls=", "calls=1")):
                with self.subTest(log=log), self.assertRaises(RuntimeError):
                    check(log, pending=False, utf8=True, cancel=cancel)
            with self.assertRaises(RuntimeError):
                check(prompt + reply + done, pending=False, utf8=True, cancel=not cancel)
            with self.assertRaises(RuntimeError):
                history(prompt + reply + done + (terminal if cancel else ""),
                        copied=not cancel, utf8=True, cancel=cancel)

    def test_two_messages_require_matching_calls_and_a_single_owner(self):
        check = window["check_document_series"]
        history = window["check_files_history"]
        first = ("native: Windows dialog parked pid=7 calls=45 saved_bytes=8192\r\n"
                 "native: Windows dialog resumed pid=7 calls=45\r\n")
        second = "native: Windows dialog parked pid=7 calls=47 saved_bytes=8192\r\n"
        reply = "native: Windows dialog resumed pid=7 calls=47\r\n"
        terminal = "desktop: builtin terminal opened window=4\r\n"
        for cancel in [False, True]:
            status = "52 exit=2" if cancel else "57 exit=0"
            done = (f"native: Windows ring3 pid=7 calls={status} load_ms=2 run_ms=1 "
                    "peak_threads=1 unknown=0\r\n")
            before = first + second
            end = before + reply + done
            check(before, pending=True, cancel=cancel)
            check(end, pending=False, cancel=cancel)
            history(end + ("" if cancel else terminal), copied=not cancel,
                    utf8=True, cancel=cancel, series=True)
            for bad in (first, before + terminal, before + reply, second + first,
                        before.replace("calls=47", "calls=45"),
                        first + second.replace("pid=7", "pid=8")):
                with self.subTest(log=bad), self.assertRaises(RuntimeError):
                    check(bad, pending=True, cancel=cancel)
            for bad in (end + done, before + done, end.replace("calls=47", "calls=49"),
                        before + reply.replace("pid=7", "pid=8") + done,
                        before + reply + done.replace("pid=7", "pid=8"),
                        before + reply + done.replace(status, "56 exit=0"),
                        end.replace("unknown=0", "unknown=1"),
                        end + "compat offloaded to AP worker"):
                with self.subTest(log=bad), self.assertRaises(RuntimeError):
                    check(bad, pending=False, cancel=cancel)
            with self.assertRaises(RuntimeError):
                check(end, pending=False, cancel=not cancel)
            with self.assertRaises(RuntimeError):
                history(end + (terminal if cancel else ""), copied=not cancel,
                        utf8=True, cancel=cancel, series=True)

    def test_document_volume_must_be_mounted_before_opening_files(self):
        check = window["check_document_boot"]
        mounted = "Orbita OS: orbitafs medium=unknown capacity=15 MiB 955 KiB\r\n"
        check(mounted)
        for value in ["", "Orbita OS: persistent disk unavailable",
                      "usb: RAM only: protected USB source", mounted + "usb: RAM only: ambiguous USB storage"]:
            with self.subTest(log=value), self.assertRaisesRegex(RuntimeError, "seeded OrbitaFS disk"):
                check(value)

    def test_files_approval_precedes_the_program_and_the_terminal(self):
        check = window["check_files_history"]
        terminal = "desktop: builtin terminal opened window=3\r\n"
        script = "shell-clock: report\r\n"
        app = ("native: Windows dialog parked pid=7 calls=43 saved_bytes=4096\r\n"
               "native: Windows dialog resumed pid=7 calls=43\r\n"
               "native: Windows ring3 pid=7 calls=52 exit=0 load_ms=1 run_ms=2 unknown=0\r\n")
        check("Orbita OS: UEFI entry reached\r\n")
        check(app + terminal, copied=True)
        for log in [terminal, script, app, "native: ORBIMG console bytes=17\r\n"]:
            with self.subTest(before=log), self.assertRaises(RuntimeError):
                check(log)
        for log in [app, terminal + app, script + app + terminal, app + script + terminal]:
            with self.subTest(after=log), self.assertRaises(RuntimeError):
                check(log, copied=True)

    def test_direct_win64_commands_and_source_integrity(self):
        from hashlib import sha256

        command = window["review_command"]
        for name in ("window.exe", "w64devkit.exe", "nsis.exe"):
            self.assertEqual(command(name, False), "compat open " + name)
            self.assertEqual(command(name, True), "run " + name)
            self.assertEqual(command(name, True, bare=True), "./" + name)
        self.assertEqual(command("window32.exe", False, bare=True), "compat open window32.exe")
        data = b"MZ input"
        digest = sha256(data).hexdigest()
        with patch("builtins.print"):
            window["check_source"]({"sample": data}.__getitem__, "sample", digest)
        with self.assertRaisesRegex(RuntimeError, "executable changed"):
            window["check_source"](lambda _: data + b"x", "sample", digest)

    def test_wrong_size_digest_and_links_stop_before_guest_media_creation(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "input"
            for length in [39055, 39056, 39057]:
                source.write_bytes(b"MZ" + bytes(length - 2))
                with self.assertRaises(ValueError):
                    window["prepare_launcher"](source, root)
            link = root / "alias"
            link.symlink_to(source)
            with self.assertRaises(ValueError):
                window["prepare_launcher"](link, root)
            self.assertFalse((root / "w64devkit.exe").exists())

    def test_wizard_requires_verified_sources_and_guest_bytes(self):
        fixture = runpy.run_path(str(HERE / "build-compat-nsis.py"))
        with TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "sample"
            out = root / "checked"
            for n in (7167, 7168, 7169):
                source.write_bytes(b"MZ" + bytes(n - 2))
                with self.assertRaises(ValueError):
                    window["prepare_wizard"](source, root)
            self.assertFalse((root / "nsis.exe").exists())
            ui = root / "Contrib/UIs/ui.c"
            ui.parent.mkdir(parents=True)
            for data in (b"unverified", bytes(32769)):
                ui.write_bytes(data)
                with self.assertRaises(ValueError):
                    fixture["source_files"](root, out)
            self.assertFalse(out.exists())

    def test_wizard_page_marker_requires_exact_page_and_real_caption(self):
        window["check_page"]("nsis user interface - testing page 102", 102)
        for text in ("nsis 102", "testing 102", "nsis testing 1020", "nsis testing 104"):
            with self.assertRaises(RuntimeError):
                window["check_page"](text, 102)

    def test_button_row_requires_a_single_bounded_highlight(self):
        def locate(y_ranges):
            frame = bytearray(192 * 160 * 3)
            for y0, y1 in y_ranges:
                for y in range(y0, y1):
                    start = (y * 192 + 30) * 3
                    frame[start:start + 120 * 3] = bytes((48, 118, 229)) * 120
            return window["button_row"]((192, 160, frame), (30, 10, 150, 150))

        self.assertEqual(locate([(70, 116)]), 93)
        for bad in ([], [(30, 35)], [(10, 120)], [(30, 52), (102, 124)]):
            with self.assertRaises(RuntimeError):
                locate(bad)

    def test_faults_and_reboots_do_not_pass(self):
        with TemporaryDirectory() as temp:
            log = Path(temp) / "serial"
            for fault in ("PANIC:", "Exception Type", "UEFI entry reached"):
                log.write_text("UEFI entry reached\n" + fault)
                with self.assertRaises(RuntimeError):
                    window["verify_guest"](log)
            log.write_text("UEFI entry reached\n")
            window["verify_guest"](log)


if __name__ == "__main__":
    unittest.main()
