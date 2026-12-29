"""Offline linked admission evidence. The traces below are parser fixtures."""
from pathlib import Path
import re
import runpy
import platform
import shutil
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
API = runpy.run_path(str(HERE / "qemu-source-linked.py"))
READER = """native: Linux ring3 pid=2 calls=9 exit=0 load_ms=1 run_ms=1 peak_threads=1 unknown=0
native: console entry pid=2 reader=true prepare_us=800 entering_us=2200
"""
BODY = """native: linked command pid=3 bytes=35544 sdk=0 network=offline exit=0 calls=31 timers=0 enosys=0 stdout=14 stderr=0 elapsed_ms=12
linux: command pid=3 prepare_ms=5 run_ms=7
native: command mapped pid=3 prepare_us=5500
native: command finished pid=3 end_us=15400
linux: command pid=3 local_calls=16
source-linked: pid=3 system_bytes=2220792 opened_us=2800 verified_us=7200 mapped_us=8300
"""
REFUSAL = "source-linked: rejected pid=3 stage=admission opened_us=2800 refused_us=7100\n"
SUMMARY = """source-root: pid=2 tables=3 supervisor_2m=8
native: source reader_pid=2 bytes=35544 header_bytes=848 regions=4 begin_us=1000 access_us=100 reader_open_us=300 reader_run_us=1100 check_us=200 ready_us=2700
source-extra: pid=2 bytes=646
source-stack: pid=2 committed_bytes=8192 initial_bytes=192 free_bytes=8000
source-code: pid=2 sparse_rx_bytes=4096
source-reader: pid=2 embedded_bytes=3371
"""
TRACE = READER + BODY + SUMMARY


def result(log=TRACE, mode="normal"):
    return API["metrics"](log, embedded=True, reader_profile="both", mode=mode)


class Evidence(unittest.TestCase):
    def test_linked_metrics_keep_source_and_system_reads_separate(self):
        sample = result()
        self.assertEqual(sample["reader_input_bytes"], 1494)
        self.assertEqual(sample["source_to_mapped_us"], 7300)
        self.assertEqual(sample["source_to_finish_us"], 14400)
        self.assertEqual(sample["system_read_verify_us"], 4400)
        self.assertEqual(sample["mapping_us"], 1100)
        self.assertEqual(sample["system_bytes"], 2220792)
        self.assertNotIn("entering_us", sample)
        self.assertEqual(result("shell-clock: direct begin_us=990 returned_us=16000\n" + TRACE), sample)

    def test_refuse_duplicates_reordered_profiles_errors_or_missing_clocks(self):
        for line in TRACE.splitlines(keepends=True):
            for replacement in ("", line + line):
                if not replacement and "local_calls" in line:
                    self.assertEqual(result(TRACE.replace(line, "")), result())
                    continue
                with self.subTest(line=line), self.assertRaises(ValueError):
                    result(TRACE.replace(line, replacement))
        for src, dst in (("pid=3", "pid=2"), ("calls=9", "calls=5"), ("exit=0", "exit=1"),
                         ("35", "36"), ("linked command", "ORBIMG command"),
                         ("calls=31", "calls=0"), ("enosys=0", "enosys=1"),
                         ("network=offline", "network=online"), ("stdout=14", "stdout=13"),
                         ("bytes=646", "bytes=480"), ("bytes=2220792", "bytes=2220791"),
                         ("mapped_us=8300", "mapped_us=7100"), ("verified_us=7200", "verified_us=2700"),
                         ("opened_us=2800", "opened_us=2699"), ("end_us=15400", "end_us=8299"),
                         ("ready_us=2700", "ready_us=2699"), ("local_calls=16", "local_calls=32"),
                         ("prepare_ms=5", "prepare_ms=3"), ("reader=true", "reader=false"),
                         ("embedded_bytes=3371", "embedded_bytes=1695"), ("free_bytes=8000", "free_bytes=4000")):
            with self.subTest(src=src), self.assertRaises(ValueError):
                result(TRACE.replace(src, dst))
        for extra in ("PANIC:", "native: old command", "source-linked: pid=4", "desktop: load elf"):
            with self.assertRaises(ValueError):
                result(TRACE + extra)

    def test_damaged_components_need_an_explicit_refusal_before_mapping(self):
        rejection = READER + REFUSAL + SUMMARY
        for mode in ("bad-loader", "bad-libc"):
            proof = result(rejection, mode)
            self.assertTrue(proof["rejected_at_admission"])
            self.assertNotIn("command_calls", proof)
            for bad in (TRACE, READER + SUMMARY, rejection + BODY, rejection + REFUSAL,
                        rejection.replace("pid=3", "pid=2"), rejection.replace("7100", "2700")):
                with self.assertRaises(ValueError):
                    result(bad, mode)
        with self.assertRaises(ValueError):
            result(rejection)

    @unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                         and shutil.which("gcc"), "needs Linux x86-64 gcc")
    def test_signal_queue_fixture_checks_linux_and_the_complete_reply(self):
        with tempfile.TemporaryDirectory() as directory:
            program = Path(directory, "probe")
            with self.assertRaises(ValueError):
                API["local_probe"](program, "other")
            probe = API["local_probe"](program, "signal-queue")
            result = subprocess.run([program], capture_output=True, timeout=10)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, probe.output, b""))
            self.assertEqual(API["input_file"](program, probe.executable), program.read_bytes())
            with self.assertRaises(FileExistsError):
                API["local_probe"](program, "signal-queue")
        marker = (TRACE.replace("35544", str(probe.executable[0]))
                  .replace("bytes=646", f"bytes={probe.extra}")
                  .replace("header_bytes=848", f"header_bytes={probe.headers}")
                  .replace("stdout=14", f"stdout={len(probe.output)}"))

        def verify(log):
            return API["metrics"](log, embedded=True, reader_profile="both", mode="normal", probe=probe)
        self.assertEqual(verify(marker)["command"], "signal-queue")
        for bad in (TRACE, marker.replace("enosys=0", "enosys=1"), marker.replace("exit=0", "exit=1"),
                    marker.replace("stderr=0", "stderr=1")):
            with self.assertRaises(ValueError):
                verify(bad)
        with self.assertRaises(ValueError):
            API["select"]("normal", False, True, probe)

    @unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                         and shutil.which("gcc") and shutil.which("prlimit"), "needs Linux x86-64 gcc and prlimit")
    def test_breakpoint_fixture_requires_the_actual_program_size_and_reply(self):
        with tempfile.TemporaryDirectory() as directory:
            program = Path(directory, "probe")
            probe = API["breakpoint_case"](program)
            result = subprocess.run(["prlimit", "--core=0", "--", program],
                                    capture_output=True, timeout=10)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, probe.output, b""))
            self.assertEqual(API["input_file"](program, probe.executable), program.read_bytes())
            with self.assertRaises(FileExistsError):
                API["breakpoint_case"](program)
        marker = (TRACE.replace("35544", str(probe.executable[0]))
                  .replace("bytes=646", f"bytes={probe.extra}")
                  .replace("header_bytes=848", f"header_bytes={probe.headers}")
                  .replace("stdout=14", f"stdout={len(probe.output)}"))

        def verify(log):
            return API["metrics"](log, embedded=True, reader_profile="both", mode="normal", probe=probe)
        self.assertEqual(verify(marker)["command"], "breakpoint")
        for bad in (TRACE, marker.replace("sdk=0", "sdk=1"), marker.replace("exit=0", "exit=133"),
                    marker.replace("exit=0", "exit=139"), marker.replace("stderr=0", "stderr=1"),
                    marker.replace("enosys=0", "enosys=1")):
            with self.assertRaises(ValueError):
                verify(bad)
        with self.assertRaises(ValueError):
            API["select"]("normal", True, False, probe)

    def test_copy_is_not_a_stdout_probe_and_uses_the_original_program(self):
        copy = TRACE.replace("35544", "76272").replace("stdout=14", "stdout=0").replace("bytes=646", "bytes=710")
        verify = lambda log: API["metrics"](log, embedded=True, reader_profile="both", mode="normal", dd=True)
        self.assertEqual(verify(copy)["reader_input_bytes"], 1558)
        self.assertEqual(verify(copy)["command"], "dd")
        self.assertEqual(verify(copy)["stdout_bytes"], 0)
        with self.assertRaises(ValueError):
            verify(TRACE)
        with self.assertRaises(ValueError):
            result(copy)
        for src, bad in (("stdout=0", "stdout=14"), ("bytes=710", "bytes=646"), ("76272", "35544")):
            with self.assertRaises(ValueError):
                verify(copy.replace(src, bad))

    def test_batched_reads_need_both_complete_objects_and_verified_callbacks(self):
        marker = "source-disk: pid=3 requests=9 sectors=4407 callback_bytes=1806336\n"
        sample = TRACE.replace(SUMMARY, marker + SUMMARY)
        verify = lambda log: API["metrics"](log, embedded=True, reader_profile="both", mode="normal", batched=True)
        self.assertEqual(verify(sample)["system_requests"], 9)
        with self.assertRaises(ValueError):
            result(sample)
        for bad in ("", marker + marker, marker.replace("pid=3", "pid=2"),
                    marker.replace("=9", "=69"), marker.replace("4407", "4406"),
                    marker.replace("1806336", "0")):
            with self.assertRaises(ValueError):
                verify(sample.replace(marker, bad))

    def test_catalog_case_checks_all_four_modules_and_the_seven_call_reader(self):
        segment = (SUMMARY.replace("35544", "97048").replace("header_bytes=848", "header_bytes=792")
                   .replace("bytes=646", "bytes=868"))
        start = READER.replace("calls=9", "calls=7")
        command = (BODY.replace("35544", "97048").replace("stdout=14", "stdout=19")
                   .replace("system_bytes=2220792", "system_bytes=2803984"))
        disk = "source-disk: pid=3 requests=12 sectors=5565 callback_bytes=2064384\n"
        trace = start + command + disk + segment

        def verify(log, mode="normal", batched=True):
            return API["metrics"](log, embedded=True, reader_profile="both", mode=mode,
                                  bc=True, batched=batched)

        sample = verify(trace)
        self.assertEqual(sample["command"], "bc")
        self.assertEqual(sample["reader_input_bytes"], 1660)
        self.assertEqual(sample["system_requests"], 12)
        self.assertEqual(sample["system_bytes"], 2803984)
        self.assertEqual(sample["stdout_bytes"], 19)
        self.assertEqual(verify(trace.replace(disk, ""), batched=False)["reader_calls"], 7)
        for original, modified in (("calls=7", "calls=9"), ("bytes=868", "bytes=710"),
                                   ("header_bytes=792", "header_bytes=848"), ("97048", "76272"),
                                   ("2803984", "2220792"), ("stdout=19", "stdout=14"),
                                   ("requests=12", "requests=9"), ("5565", "5564"),
                                   ("2064384", "1806336"), (disk, ""), (disk, disk * 2)):
            with self.subTest(modified=modified), self.assertRaises(ValueError):
                verify(trace.replace(original, modified))
        denial = start + REFUSAL + segment
        for mode in ("bad-readline", "bad-dependent"):
            self.assertTrue(verify(denial, mode, False)["rejected_at_admission"])
            for log in (trace, denial + command, denial + disk, denial.replace(REFUSAL, "")):
                with self.assertRaises(ValueError):
                    verify(log, mode, False)
            with self.assertRaises(ValueError):
                result(READER + REFUSAL + SUMMARY, mode)
        with self.assertRaises(ValueError):
            verify(denial, "bad-dependent")
        with self.assertRaises(ValueError):
            API["select"]("normal", True, True)

    def test_catalog_order_pins_and_dependencies_agree_with_the_pinned_reader(self):
        reader = (HERE / "fixtures/source-command/reader.S").read_text()
        table = (HERE.parent / "crates/orbita-linux-abi/src/store/linked/catalog.rs").read_text()
        raw = reader.split(".Lnames:", 1)[1].split(".Lpath:", 1)[0]
        names = re.findall(r'\.byte (\d+)\s+\.asciz "([^"]+)"', raw)
        entries = re.findall(r'library!\("([^"]+)", (\d+), 0x([0-9a-f]+), \[([^]]+)\]\)', table)
        self.assertEqual(len(entries), 13)
        self.assertEqual([name for _, name in names], ["libc.so.6"] + [row[0] for row in entries])
        self.assertTrue(all(int(n) == len(name) + 1 for n, name in names))
        self.assertEqual(len(set(name for _, name in names)), 14)
        for name, length, dependencies, words in entries:
            digest = bytes(int(word, 16) for word in re.findall(r"0x([a-f0-9]{2})", words))
            self.assertEqual(len(digest), 32)
            if name in ("libreadline.so.8", "libtinfo.so.6"):
                key, mask = ("READLINE", 0x801) if name == "libreadline.so.8" else ("TINFO", 1)
                self.assertEqual((int(length), digest.hex()), API[key])
                self.assertEqual(int(dependencies, 16), mask)

    def test_dependency_pins_agree_with_the_native_consumer(self):
        store = HERE.parent / "crates/orbita-linux-abi/src/store/linked.rs"
        for name, pin in (("LOADER", API["LOADER"]), ("C_LIBRARY", API["LIBC"])):
            text = store.read_text().split("const " + name + ": Pin = Pin {", 1)[1].split("};", 1)[0]
            length = int(re.search(r"len: (\d+)", text).group(1))
            digest = bytes(int(word, 16) for word in re.findall(r"0x([a-f0-9]{2})", text))
            self.assertEqual((length, digest.hex()), pin)
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory, "client")
            source.write_bytes(bytes(API["PROGRAM"][0]))
            with self.assertRaises(ValueError):
                API["fixture"](Path(directory), source, source, "normal")
            self.assertFalse(Path(directory, "old").exists())


if __name__ == "__main__":
    unittest.main()
