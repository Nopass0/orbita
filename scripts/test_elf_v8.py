#!/usr/bin/env python3
"""No network, package installation or host execution is required."""
import io
import json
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

    def test_vue_only_accepts_pinned_non_symlink_and_source_literal(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "vue.global.js"
            path.write_bytes(bytes(562_700))
            with self.assertRaises(ValueError):
                build["dom_header"](path)
            other = path.with_name("other.js")
            other.symlink_to(path)
            with self.assertRaises(ValueError):
                build["dom_header"](other)
            body = build["dom_header"]
            for source in (b')orbitaV8"', b"\x00", bytes((1 << 20) + 1)):
                with patch.dict(body.__globals__, dom_sources=lambda _: {"counter": source}):
                    with self.assertRaises(ValueError):
                        body(path)

    def test_browser_probe_requires_two_distinct_bounded_updates(self):
        self.assertEqual(guest["network_devices"]("v8-dom"), guest["network_devices"]("v8"))
        prefix = "[app] v8.dom: "
        chunks = []
        for state in (41, 42):
            rows = [
                [1, 0, "output", [["id", "value"]], ""],
                [2, 1, "#text", [], str(state)],
                [3, 0, "div", [["class", "bar"], ["style", f"width: {2*state}%;"]], ""],
                [4, 0, "button", [["id", "add"]], ""],
                [5, 0, "#text", [], "Vue 3.5.13"],
            ] + [[key, 0, "p", [], ""] for key in range(6, 21)]
            message = [rows, [], [], None, state == 42, None, None, 0]
            raw = json.dumps(message).encode()
            for i in range(0, len(raw), 80):
                chunks.append(prefix + f"{state} {i} " + raw[i:i + 80].hex())
        chunks.append(prefix + "dom_us=60 vue_us=40 mount_us=70 click_us=20")
        lines = self.lines[:-3] + chunks + self.lines[-3:]
        log = "\n".join(lines)
        guest["verify"]("v8-dom", log)
        self.assertEqual(guest["guest_timings"]("v8-dom", log)["click_us"], 20)
        with self.assertRaises(ValueError):
            guest["verify"]("v8", log)
        for broken in [
            log.replace(prefix + "42 0 ", prefix + "42 1 "),
            log.replace(prefix + "42 ", prefix + "41 "),
            log.replace("click_us=20", "click_us=-2"),
            log.replace("dom_us=60", "dom_us=1234567890123"),
            log.replace(chunks[-2], ""),
            log.replace(chunks[0], chunks[0] + "\n" + chunks[0]),
            log.replace("3432", "3431"),
            "\n".join(self.lines),
        ]:
            with self.assertRaises(ValueError):
                guest["verify"]("v8-dom", broken)

    def test_worker_never_includes_fixture_launch_or_user_script(self):
        out = io.BytesIO()
        build["pack"](out, b"worker", {}, worker=True)
        self.assertEqual(out.getvalue()[:4], b"\x1f\x8b\x08\x08")
        self.assertTrue(out.getvalue()[10:].startswith(b"orbita-v8-4m\0"))
        out.seek(0)
        with tarfile.open(fileobj=out, mode="r:gz") as archive:
            self.assertEqual(archive.getnames(), ["home/v8"])
        with self.assertRaises(ValueError):
            build["pack"](io.BytesIO(), b"worker", {}, trace=True, worker=True)
        with self.assertRaises(ValueError):
            build["archive"](Path("unused"), Path("unused"), vue=Path("unused"), worker=True)
        header = build["dom_header"]()
        self.assertIn(b"char bootstrap[]", header)
        self.assertNotIn(b"char framework[]", header)
        self.assertNotIn(b"char counter[]", header)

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
