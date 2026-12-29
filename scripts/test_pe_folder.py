"""Offline tests for direct PE evidence. All log messages here are synthetic."""
from hashlib import sha256
import json
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, call, patch


HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
DRIVER = runpy.run_path(str(HERE / "qemu-pe-folder.py"))
RECORDS = DRIVER["records"]
EXERCISE = DRIVER["exercise"]
PAGE = DRIVER["UPSTREAM"]["NROFF_PAGE"]
PAGES = tuple((b"manual" + word, PAGE.replace(b"orbita", word))
              for word in (b"before", b"after!", b"secret"))
STATUSES = (b"0", b"0", b"1", b"1", b"1")


def trace():
    log = "UEFI entry reached\r\n"
    for index, status in enumerate(STATUSES):
        stdout, stderr = (len(PAGE), 0) if index < 2 else (0, 32)
        log += ("native: PE32+ console bytes=184472 regions=9\r\n"
                f"native: Windows ring3 pid={index+11} calls=25 exit={int(status)} load_ms=0 "
                "run_ms=10 peak_threads=1 unknown=0\r\n"
                f"native: PE32+ streams stdout={stdout} stderr={stderr}\r\n")
    return log


class PeFolder(unittest.TestCase):
    def test_accepts_only_five_checked_native_commands(self):
        for ending in ("\r\n", "\n"):
            evidence = RECORDS(trace().replace("\r\n", ending), STATUSES, PAGES)
            self.assertEqual(list(evidence), ["first", "second", "missing", "outside", "parent"])
            self.assertEqual([row["pid"] for row in evidence.values()], [11, 12, 13, 14, 15])

    def test_rejects_fallback_incomplete_streams_or_reused_pid(self):
        for source, replacement in (
            ("pid=11", "pid=12"), ("pid=11", "pid=0"), ("calls=25", "calls=0"),
            ("unknown=0", "unknown=1"), ("peak_threads=1", "peak_threads=2"),
            ("exit=0", "exit=1"), ("regions=9", "regions=8"), ("184472", "184471"),
            ("native: PE32+", "native: ORBIMG"), ("native: Windows", "native: Linux"),
            ("stderr=0", "stderr=5"), ("stdout=0", "stdout=1"), ("stderr=32", "stderr=0"),
            ("native: PE32+ streams", "missing"), ("UEFI entry reached", "missing"),
        ):
            with self.subTest(replacement=replacement), self.assertRaises(ValueError):
                RECORDS(trace().replace(source, replacement, 1), STATUSES, PAGES)
        for suffix in ("compat offloaded to AP worker", "native: ORBIMG", "PANIC:",
                       "Exception Type", "native: Windows rejected service=Open", trace()):
            with self.subTest(suffix=suffix), self.assertRaises(ValueError):
                RECORDS(trace() + suffix, STATUSES, PAGES)

    def test_no_process_fault_or_status_mismatch_can_count_as_a_denial(self):
        for code in (0, 126, 139, -1):
            statuses = [*STATUSES]
            statuses[2] = str(code).encode()
            with self.subTest(code=code), self.assertRaises(ValueError):
                RECORDS(trace().replace("exit=1", f"exit={code}", 1), statuses, PAGES)
        for bad in (STATUSES[:-1], [b"0"] * 5, [b"1"] * 5):
            with self.assertRaises(ValueError):
                RECORDS(trace(), bad, PAGES)

    def test_refuses_a_different_pe_of_the_pinned_size(self):
        with TemporaryDirectory() as directory:
            path = Path(directory) / "input.exe"
            path.write_bytes(b"MZ" + bytes(DRIVER["PE_SIZE"] - 2))
            with self.assertRaises(ValueError):
                DRIVER["fixture"](path, Path(directory))
            self.assertFalse((path.parent / "nroff.exe").exists())

    def test_keeps_three_independent_documents(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            with patch.dict(DRIVER["UPSTREAM"], prepare_windows=Mock()) as upstream:
                pages = DRIVER["fixture"](root / "input.exe", root)
                upstream["prepare_windows"].assert_called_once_with(root / "input.exe", root, "nroff")
            self.assertEqual(len(set(pages)), 3)
            for name, (manual, rendered) in zip(("grant/page.1", "next.1", "private.1"), pages):
                self.assertEqual((root / name).read_bytes(), manual)
                self.assertIn(manual.splitlines()[2], rendered)
                self.assertEqual(len(rendered), len(PAGE))

    def test_types_a_single_literal_grant_and_checks_persisted_bytes(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "serial.log").write_text(trace())
            status = iter(STATUSES)
            persisted = Mock(side_effect=lambda name, expected=None:
                             next(status) if name.startswith("rc") else expected)
            typed = []
            gui = dict(type_console_text=lambda line, send: typed.append(line),
                       wait_ready=Mock(), wait_for_gui_cycles=Mock())
            actions = Mock(return_value=(Mock(), None, Mock(), persisted))
            with patch.dict(EXERCISE.__globals__, actions=actions, gui=gui):
                EXERCISE(None, root, root, None, pages=PAGES, original=b"pinned bytes")
            prefix = "run --folder /home/user/grant ./nroff.exe -man "
            self.assertEqual(typed[0], prefix + "page.1 > first")
            self.assertEqual(typed[2], "cp next.1 grant/page.1")
            self.assertEqual([cmd for cmd in typed if cmd.startswith("run")], [
                prefix + "page.1 > first", prefix + "page.1 > second",
                prefix + "missing.1 > missing", prefix + "private.1 > outside",
                prefix + "../private.1 > parent",
            ])
            persisted.assert_has_calls([call("first", PAGES[0][1]), call("second", PAGES[1][1]),
                                        call("missing", b""), call("outside", b""), call("parent", b""),
                                        call("private.1", PAGES[2][0]), call("nroff.exe", b"pinned bytes")],
                                       any_order=True)
            self.assertEqual((root / "pe-folder-second.txt").read_bytes(), PAGES[1][1])


XXD_STATUS = (b"0", b"0", b"0", b"2", b"3")


def xxd_trace():
    log = "UEFI entry reached\n"
    for i, (code, stdout, stderr) in enumerate(((0, 0, 0), (0, 0, 0), (0, 11, 0), (2, 0, 45), (3, 0, 46))):
        log += ("native: PE32+ console bytes=44688 regions=8\n"
                f"native: Windows ring3 pid={i+1} calls=25 exit={code} load_ms=2 "
                "run_ms=4 peak_threads=1 unknown=0\n"
                f"native: PE32+ streams stdout={stdout} stderr={stderr}\n")
    return log


class PeXxd(unittest.TestCase):
    def test_native_file_output_and_two_distinct_errors(self):
        check = DRIVER["xxd_records"]
        results = check(xxd_trace(), XXD_STATUS)
        self.assertEqual(list(results), ["encode", "decode", "tail", "read", "write"])
        for old, new in (("pid=1", "pid=2"), ("calls=25", "calls=0"), ("unknown=0", "unknown=1"),
                         ("PE32+", "ORBIMG"), ("regions=8", "regions=9"), ("44688", "44687"),
                         ("stdout=0", "stdout=1"), ("stdout=11", "stdout=10"),
                         ("stderr=46", "stderr=0"), ("stderr=45", "stderr=46")):
            with self.subTest(replacement=new), self.assertRaises(ValueError):
                check(xxd_trace().replace(old, new, 1), XXD_STATUS)
        for code in (0, 2, 126, -1):
            with self.assertRaises(ValueError):
                check(xxd_trace().replace("exit=3", f"exit={code}"), [*XXD_STATUS[:4], str(code).encode()])

    def test_guest_opens_both_outputs_and_preserves_outside_file(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "serial.log").write_text(xxd_trace())
            sample = b"\0\x07\xff\x80Orbita\n"
            status = iter(XXD_STATUS)
            persisted = Mock(side_effect=lambda name, expected=None:
                             next(status) if name.startswith("rc") else expected)
            typed = []
            gui = dict(type_console_text=lambda text, send: typed.append(text),
                       wait_ready=Mock(), wait_for_gui_cycles=Mock())
            exercise = DRIVER["exercise_xxd"]
            actions = Mock(return_value=(Mock(), None, Mock(), persisted))
            with patch.dict(exercise.__globals__, actions=actions, gui=gui):
                exercise(None, root, root, None, original=b"original", sample=sample, protected=b"private")
            prefix = "run --folder /home/user/grant ./xxd.exe "
            self.assertEqual([cmd for cmd in typed if cmd.startswith("run")], [
                prefix + "-p -u -c 8 sample.bin dump.hex", prefix + "-r -p dump.hex copy.bin",
                prefix + "-p -s -5 copy.bin > tail", prefix + "-p ../source.hex",
                prefix + "-p sample.bin ../source.hex",
            ])
            self.assertEqual([cmd for cmd in typed if cmd.startswith("cp ")], ["cp sample.bin grant/sample.bin"])
            persisted.assert_has_calls([
                call("grant/dump.hex", b"0007FF804F726269\n74610A\n"), call("grant/copy.bin", sample),
                call("tail", b"626974610a\n"), call("xxd.exe", b"original"),
                call("source.hex", b"private"), call("source.hex", b"private"),
            ], any_order=True)
            result = json.loads((root / "pe-xxd.json").read_bytes())
            self.assertEqual(result["sample_sha256"], sha256(sample).hexdigest())
            self.assertEqual(result["processes"]["write"]["exit"], 3)


if __name__ == "__main__":
    unittest.main()
