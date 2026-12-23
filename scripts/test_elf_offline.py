"""Validate offline compiler fixtures without executing any ELF code."""
from pathlib import Path
import runpy
import tarfile
import tempfile
import unittest
from unittest.mock import patch

scripts = Path(__file__).parent
fixture = runpy.run_path(str(scripts / "elf-fixture.py"))
runner = runpy.run_path(str(scripts / "qemu-elf.py"))


class OfflineCompiler(unittest.TestCase):
    def test_local_ipc_probe_uses_the_guest_compiler_and_no_ip_sockets(self):
        profiles, commands = fixture["script"]("process-local")
        self.assertEqual(profiles, ["tcc"])
        self.assertEqual(commands, [["@offline", "/usr/bin/tcc", "-run", "/tmp/process-local.c"]])
        with tempfile.TemporaryDirectory() as tmp, patch.dict(
                fixture["archive"].__globals__, catalog=lambda _: []):
            file = Path(tmp) / "local.tgz"
            fixture["archive"]("process-local", file, Path(tmp), False)
            with tarfile.open(file) as tar:
                self.assertEqual(set(tar.getnames()), {"test.args", "tmp/process-local.c"})
                source = tar.extractfile("tmp/process-local.c").read()
                for token in (b"sigtimedwait", b"SO_PEERCRED", b"AF_UNIX", b"ftruncate", b"symlink"):
                    self.assertIn(token, source)
                self.assertNotIn(b"AF_INET", source)

    def test_first_rebuild_then_test_and_run_network_probe(self):
        profiles, commands = fixture["script"]("compiler-offline")
        self.assertEqual(profiles, ["tcc", "tcc-source"])
        self.assertEqual(commands, [["@build-tcc"], ["@test-tcc"],
                                    ["@offline", "/tmp/tcc-built", "-run", "/tmp/no-net.c"]])
        with tempfile.TemporaryDirectory() as tmp, patch.dict(
                fixture["archive"].__globals__, catalog=lambda _: []):
            file = Path(tmp) / "test.tgz"
            fixture["archive"]("compiler-offline", file, Path(tmp), False)
            with tarfile.open(file) as tar:
                self.assertEqual(set(tar.getnames()), {"test.args", "tmp/no-net.c"})
                source = tar.extractfile("tmp/no-net.c").read()
                for required in (b"AF_INET", b"AF_INET6", b"EAFNOSUPPORT", b"AF_UNIX"):
                    self.assertIn(required, source)

    def test_offline_proof_fails_without_all_three_phases(self):
        suite = "compiler-offline"
        log = "\n".join(["UEFI entry reached", "ring3: fault-kill ok=true",
                         "elf: x86_64 syscall FS SSE OK ticks=1", "autorun3 elf-probe exit=0 ring3",
                         *runner["REQUIRED"][suite]])
        runner["verify"](suite, log)
        for marker in ("Rebuilt compiler result", "tests2 passed 9", "local socket pair ready"):
            with self.assertRaisesRegex(ValueError, "missing guest evidence"):
                runner["verify"](suite, log.replace(marker, ""))
