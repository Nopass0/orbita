#!/usr/bin/env python3
"""No network, package installation or host execution is required."""
import io
from pathlib import Path
import runpy
import tarfile
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
guest = runpy.run_path(str(HERE / "qemu-elf.py"))
build = runpy.run_path(str(HERE / "v8-fixture.py"))


class V8(unittest.TestCase):
    def setUp(self):
        self.lines = ["UEFI entry reached", "ring3: fault-kill ok=true",
                      "elf: x86_64 syscall FS SSE OK ticks=12",
                      *guest["REQUIRED"]["v8"], "autorun3 elf-probe exit=0 ring3"]
        self.lines.insert(7, "[app] v8: init_us=3000 compile_us=410 run_us=289")

    def test_offline_evidence_and_guest_costs(self):
        self.assertEqual(guest["network_devices"]("v8"),
                         ["-nic", "none", "-device", "virtio-rng-pci"])
        log = "\r\n".join(self.lines)
        guest["verify"]("v8", log)
        self.assertEqual(guest["guest_timings"]("v8", log),
                         dict(engine="V8", init_us=3000, compile_us=410, run_us=289))

    def test_missing_duplicated_reordered_and_invalid_markers_fail(self):
        for i in range(len(self.lines)):
            with self.assertRaises(ValueError):
                guest["verify"]("v8", "\n".join(self.lines[:i] + self.lines[i+1:]))
        log = "\n".join(self.lines)
        for modified in [
            log + "\n[app] elf: starting @offline\t/home/v8",
            log.replace("result=42", "result=420"),
            log.replace("run_us=289", "run_us=-289"),
            log.replace("init_us=3000 compile_us=410 run_us=289",
                        "init_us=0 compile_us=0 run_us=0"),
            "\n".join(self.lines[:6] + [self.lines[7], self.lines[6]] + self.lines[8:]),
        ]:
            with self.assertRaises(ValueError):
                guest["verify"]("v8", modified)

    def test_pin_set_and_fixed_launch(self):
        entries = build["catalog"]()
        self.assertEqual(len(entries), 13)
        self.assertEqual(entries["libnode115"][0], 12_093_268)
        out = io.BytesIO()
        build["pack"](out, b"probe", {})
        out.seek(0)
        with tarfile.open(fileobj=out, mode="r:gz") as archive:
            self.assertEqual(archive.getnames(), ["test.args", "home/v8"])
            self.assertEqual(archive.extractfile("test.args").read(), b"@offline\t/home/v8\n")

    def test_closure_cannot_follow_extracted_library_links_outside_its_directory(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            libs = root / "lib"
            libs.mkdir()
            binary = root / "probe"
            binary.write_bytes(b"test")
            for name in (build["LOADER"], build["ENGINE"]):
                (libs / name).symlink_to(binary)
            with patch.dict(build["libraries"].__globals__, dependencies=lambda _: [build["ENGINE"]]):
                with self.assertRaises(ValueError):
                    build["libraries"](binary, libs)


if __name__ == "__main__":
    unittest.main()
