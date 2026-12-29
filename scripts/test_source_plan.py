"""Exercise the pinned user reader and source-plan evidence without a VM."""
from hashlib import sha256
from pathlib import Path
import platform
import re
import runpy
import shutil
import struct
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
TOOLS = runpy.run_path(str(HERE / "build-source-plan.py"))
DRIVER = runpy.run_path(str(HERE / "qemu-source-plan.py"))
SOURCE = DRIVER["FIXTURE"]
CAPTURE = DRIVER["metrics"]
TRACE = """native: Linux ring3 pid=2 calls=4 exit=0 load_ms=8 run_ms=1 peak_threads=1 unknown=0
native: console entry pid=2 reader=true prepare_us=8000 entering_us=10100
native: source console bytes=9040 regions=3
native: Linux ring3 pid=3 calls=4 exit=23 load_ms=5 run_ms=1 peak_threads=1 unknown=0
native: console entry pid=3 reader=false prepare_us=5000 entering_us=18000
native: source streams stdout=23 stderr=0
native: source reader_pid=2 bytes=9040 header_bytes=288 regions=3 begin_us=1000 access_us=200 reader_open_us=700 reader_run_us=10000 check_us=300 ready_us=12200
"""


class Embedded(unittest.TestCase):
    def test_checked_in_image_and_source_pins_without_gnu_tools(self):
        # This check also runs on Windows. The native Linux test additionally
        # reassembles the image and compares every byte against the hex.
        normalize = lambda data: data.replace(b"\r\n", b"\n")
        source = TOOLS["SOURCE"]
        raw = normalize(source.with_name("reader.orbimg.hex").read_bytes())
        image = bytes.fromhex(raw.decode("ascii"))
        self.assertEqual(len(image), 3371)
        self.assertEqual(image[:8], b"ORBIMG\x02\x01")
        self.assertEqual(TOOLS["encode_hex"](image), raw)
        self.assertEqual(sha256(image).hexdigest(), TOOLS["READER_SHA256"])
        stage = HERE.parent / "crates/orbita-kernel/build/source_reader.rs"
        expected = re.search(r'const SOURCE_SHA256: &str = "([a-f0-9]{64})";', stage.read_text()).group(1)
        self.assertEqual(sha256(normalize(source.read_bytes())).hexdigest(), expected)
        code = HERE.parent / "crates/orbita-compat/src/native/image/source/pin.rs"
        table = code.read_text().split("const READER_DIGEST:", 1)[1].split("];", 1)[0]
        pinned = bytes(int(word, 16) for word in re.findall(r"0x([a-f0-9]{2})", table))
        self.assertEqual(sha256(image).digest(), pinned)


class OwnerMode(unittest.TestCase):
    def test_only_the_granted_reader_and_process_may_run(self):
        before = "Orbita OS: UEFI entry reached\n"
        process = TRACE.replace("pid=2 ", "pid=1 ").replace("pid=3 ", "pid=2 ")
        during = before + process
        after = during + "shell: denied\n"
        check = DRIVER["check_permissions"]
        check(before, during, after)
        for values in [(before, during, after + process), (before, during, after + before),
                       (before + process, during, after), (before, during, after + "PANIC: x"),
                       (before, before + TRACE, before + TRACE), (before, before, before),
                       (before, during, before), ("different", during, after)]:
            with self.subTest(case=values), self.assertRaises(ValueError):
                check(*values)


class Counters(unittest.TestCase):
    def test_pie_needs_one_positional_read_in_the_correct_reader(self):
        case = DRIVER["FileCommand"]("pie", SOURCE.read_bytes(), b"", DRIVER["OUTPUT"], 4, 4, 3, 416)
        records = TRACE.replace("calls=4 exit=0", "calls=5 exit=0").replace("exit=23", "exit=0")
        stack = "source-stack: pid=2 committed_bytes=8192 initial_bytes=192 free_bytes=8000\n"
        extra = "source-extra: pid=2 bytes=416\n"
        log = records + extra + stack
        result = CAPTURE(log, source=True, file_command=case)
        self.assertEqual(result["reader_input_bytes"], 704)
        self.assertEqual(result["metadata_bytes"], 416)
        candidate = case._replace(shifted=(2, 2, 512))
        proof = "source-prefix: pid=3 spans=2 pages=2 initialized_bytes=512\n"
        result = CAPTURE(log + proof, source=True, file_command=candidate)
        self.assertEqual(result["shifted_initialized_bytes"], 512)
        with self.assertRaises(ValueError):
            CAPTURE(log + proof, source=True, file_command=case)
        for bad in ("", proof + proof, proof.replace("pid=3", "pid=2"),
                    proof.replace("pages=2", "pages=1"), proof.replace("spans=2", "spans=3"),
                    proof.replace("512", "513")):
            with self.assertRaises(ValueError):
                CAPTURE(log + bad, source=True, file_command=candidate)
        for bad in (records + stack, records + extra, log + extra, log.replace("416", "400"),
                    log.replace("calls=5", "calls=4"), log.replace("pid=2 bytes=416", "pid=3 bytes=416")):
            with self.assertRaises(ValueError):
                CAPTURE(bad, source=True, file_command=case)
        with self.assertRaises(ValueError):
            CAPTURE(TRACE + extra + stack, source=True)

    def test_reader_profile_requires_exact_root_and_rx_proofs_for_this_reader(self):
        stack = "source-stack: pid=2 committed_bytes=8192 initial_bytes=192 free_bytes=8000\n"
        root = "source-root: pid=2 tables=3 supervisor_2m=8\n"
        high = "source-code: pid=2 sparse_rx_bytes=4096\n"
        for profile, proof in (("baseline", ""), ("high", high), ("root", root), ("both", root + high)):
            log = TRACE + stack + proof
            result = CAPTURE(log, source=True, reader_profile=profile)
            self.assertEqual(result["reader_profile"], profile)
            self.assertEqual(result.get("reader_root_tables"), 3 if root in proof else None)
            self.assertEqual(result.get("reader_sparse_rx_bytes"), 4096 if high in proof else None)
            for wrong in (*DRIVER["PROFILES"], "unknown"):
                if wrong != profile:
                    with self.subTest(wrong=wrong, profile=profile), self.assertRaises(ValueError):
                        CAPTURE(log, source=True, reader_profile=wrong)
        for damaged in (root + high + root, high + high + root, root.replace("=3", "=4") + high,
                        root.replace("=8", "=7") + high, root.replace("pid=2", "pid=3") + high,
                        root + high.replace("4096", "8192"), root + high.replace("pid=2", "pid=3")):
            with self.assertRaises(ValueError):
                CAPTURE(TRACE + stack + damaged, source=True, reader_profile="both")
        with self.assertRaises(ValueError):
            CAPTURE(TRACE + root + high, source=True, reader_profile="both")
        control = "\n".join(TRACE.splitlines()[2:6]).replace("source", "ORBIMG").replace("9040", "473")
        with self.assertRaises(ValueError):
            CAPTURE(control + "\n" + root + high, source=False, reader_profile="both")

    def test_embedded_reader_needs_a_compact_stack_one_exact_result_and_the_correct_pid(self):
        stack = "source-stack: pid=2 committed_bytes=8192 initial_bytes=192 free_bytes=8000\n"
        marker = "source-reader: pid=2 embedded_bytes=3371\n"
        log = TRACE + stack + marker
        result = CAPTURE(log, source=True, embedded=True)
        self.assertEqual(result["embedded_reader_bytes"], 3371)
        with self.assertRaises(ValueError):
            CAPTURE(log, source=True)
        for text in (TRACE, TRACE + marker, TRACE + stack, log + marker,
                     log.replace("pid=2 embedded", "pid=3 embedded"), log.replace("3371", "808")):
            with self.subTest(text=text), self.assertRaises(ValueError):
                CAPTURE(text, source=True, embedded=True)

    def test_disjoint_launch_timings_and_native_control(self):
        result = CAPTURE(TRACE, source=True)
        self.assertEqual(result["source_to_enter_us"], 17000)
        self.assertEqual(result["command_prepare_us"], 5000)
        control = "\n".join(TRACE.splitlines()[2:6]).replace("source", "ORBIMG").replace("9040", "473")
        self.assertEqual(CAPTURE(control, source=False)["command_prepare_us"], 5000)
        with self.assertRaises(ValueError):
            CAPTURE(control, source=True)
        with self.assertRaises(ValueError):
            CAPTURE(TRACE, source=False)

    def test_compact_stack_and_copy_proof(self):
        stack = "source-stack: pid=2 committed_bytes=8192 initial_bytes=192 free_bytes=8000\n"
        result = CAPTURE(TRACE + stack, source=True, require_compact_stack=True)
        self.assertEqual(result["reader_stack_bytes"], 8192)
        self.assertEqual(result["reader_free_bytes"], 8000)
        for marker in ("", stack + stack, stack.replace("pid=2", "pid=3"),
                       stack.replace("8192", "2097152"), stack.replace("192 free", "208 free"),
                       stack.replace("192 free_bytes=8000", "193 free_bytes=7999"),
                       stack.replace("192 free_bytes=8000", "3088 free_bytes=5104")):
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                CAPTURE(TRACE + marker, source=True, require_compact_stack=True)
        copy = (TRACE.replace("9040", "8664").replace("calls=4 exit=23", "calls=11 exit=0")
                .replace("stdout=23", "stdout=7")) + stack
        refused = copy.replace("calls=11 exit=0", "calls=4 exit=4").replace("stdout=7", "stdout=0")
        self.assertEqual(CAPTURE(copy, source=True, copy_bytes=8664)["exit_code"], 0)
        self.assertEqual(CAPTURE(refused, source=True, copy_bytes=8664, collision=True)["exit_code"], 4)
        for log in (refused, copy.replace("calls=11", "calls=9"), copy.replace("8664", "9040")):
            with self.assertRaises(ValueError):
                CAPTURE(log, source=True, copy_bytes=8664)

    def test_bad_identity_geometry_timings_and_exit_never_count_as_success(self):
        for a, b in (("reader=true", "reader=false"), ("reader_pid=2", "reader_pid=3"),
                     ("calls=4", "calls=5"), ("header_bytes=288", "header_bytes=9040"),
                     ("exit=23", "exit=0"), ("unknown=0", "unknown=1"), ("stdout=23", "stdout=22"),
                     ("ready_us=12200", "ready_us=12201"), ("prepare_us=8000", "prepare_us=10100"),
                     ("entering_us=18000", "entering_us=12000"), ("bytes=9040", "bytes=473")):
            with self.subTest(a=a), self.assertRaises(ValueError):
                CAPTURE(TRACE.replace(a, b), source=True)
        for log in (TRACE + TRACE, TRACE + "PANIC:", TRACE.split("\n", 1)[-1]):
            with self.assertRaises(ValueError):
                CAPTURE(log, source=True)


@unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                     and shutil.which("as") and shutil.which("ld"), "requires Linux x64 GNU binutils")
class Reader(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        cls.image = TOOLS["reader"](cls.root)
        # Link the same freestanding .text for the host kernel. The only
        # program run here is the reader, never a supplied executable.
        cls.helper = cls.root / "reader"
        subprocess.run(["ld", "-m", "elf_x86_64", "-nostdlib", "-static", "-z", "noexecstack",
                        "-Ttext", "0x400000", "-o", cls.helper, cls.root / "reader.o"], check=True)

        cls.high = cls.root / "high-reader"
        subprocess.run(["ld", "-m", "elf_x86_64", "-nostdlib", "-static", "-z", "noexecstack",
                        "-Ttext", hex(80 << 39), "-o", cls.high, cls.root / "reader.o"], check=True)

    def consume(self, data, expected_status):
        # Exercise both addresses on every happy and refusal path. Identical
        # code must read the same prefix and produce the same complete plan.
        answers = []
        for helper in (self.helper, self.high):
            with tempfile.TemporaryFile() as f:
                f.write(data)
                f.seek(0)
                run = subprocess.run([helper], stdin=f, capture_output=True, timeout=5)
                self.assertEqual(run.returncode, expected_status)
                self.assertEqual(run.stderr, b"")
                if expected_status:
                    self.assertEqual(run.stdout, b"")
                answers.append((f.tell(), run.stdout))
        self.assertEqual(answers[0], answers[1])
        return answers[0]

    def test_sparse_reader_has_no_relocations_or_address_fixups(self):
        relocations = subprocess.check_output(["readelf", "-rW", self.root / "reader.o"])
        self.assertNotIn(b"R_X86_64_", relocations)
        for helper, entry in ((self.helper, 0x400000), (self.high, 80 << 39)):
            raw = helper.read_bytes()
            self.assertEqual(struct.unpack_from("<Q", raw, 24)[0], entry)
            self.assertEqual(raw[4096:4096 + len(self.image) - 48], self.image[48:])

    def test_pin_and_private_abi(self):
        raw = TOOLS["SOURCE"].with_name("reader.orbimg.hex").read_bytes().replace(b"\r\n", b"\n")
        self.assertEqual(TOOLS["encode_hex"](self.image), raw)
        self.assertEqual(self.image[:8], b"ORBIMG\x02\x01")
        self.assertEqual(self.image[48:], self.helper.read_bytes()[4096:4096 + len(self.image) - 48])

    def test_static_header_only_exact_reply_used_by_the_native_tests(self):
        sample = SOURCE.read_bytes()
        expected = struct.pack("<8s4I", b"ORBRNG\x01\x01", 0x401000, 4, 3, 0)
        expected += b"".join(struct.pack("<5I", *row) for row in (
            (0x400000, 0, 0x120, 0x120, 4), (0x401000, 4096, 0x58, 0x58, 5),
            (0x402000, 8192, 0x11, 0x11, 4)))
        self.assertEqual(self.consume(sample, 0), (288, expected))
        # Changing byte 288 and all later bytes cannot affect header parsing.
        self.assertEqual(self.consume(sample[:288] + bytes(len(sample) - 288), 0), (288, expected))

    def test_private_copy_has_shifted_code_and_data_and_runs_on_linux(self):
        with tempfile.TemporaryDirectory() as root:
            program, data = TOOLS["copy_fixture"](root)
            used, reply = self.consume(program, 0)
            self.assertEqual(used, 288)
            self.assertEqual(len(reply), 84)
            self.assertEqual(struct.unpack_from("<8s4I", reply), (b"ORBRNG\x01\x01", 0x401025, 4, 3, 0))
            code, rw = struct.unpack_from("<5I", reply, 44), struct.unpack_from("<5I", reply, 64)
            self.assertEqual(code[:2], (0x401025, 0x1025))
            self.assertTrue(0 < code[2] == code[3] < 4096)
            self.assertEqual(code[4], 5)
            self.assertEqual(rw, (0x40302b, 0x202b, 4, 4100, 6))

            # Only execute the locally assembled fixed fixture in this private directory.
            def run(status, *args):
                proc = subprocess.run(["./old", *args], cwd=root, capture_output=True, timeout=5)
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                                 (status, b"Copied\n" if status == 0 else b"", b""))

            run(2)
            run(3, "missing", "clone")
            run(0, "sample", "clone")
            clone = Path(root, "clone")
            self.assertEqual(clone.read_bytes(), data)
            self.assertEqual(clone.stat().st_mode & 0o077, 0)
            run(4, "old", "clone")
            run(4, "sample", "sample")
            self.assertEqual(clone.read_bytes(), data)
            self.assertEqual(Path(root, "sample").read_bytes(), data)
            self.assertEqual(Path(root, "old").read_bytes(), program)
            Path(root, "empty").touch()
            run(0, "empty", "blank")
            self.assertEqual(Path(root, "blank").read_bytes(), b"")
            Path(root, "alias").symlink_to("sample")
            run(3, "alias", "aliascopy")
            run(4, "sample", "alias")
            self.assertEqual(Path(root, "sample").read_bytes(), data)

    def test_static_template_must_fit_the_declared_initialized_and_memory_ranges(self):
        sample = bytearray(SOURCE.read_bytes())
        data, tls = 64 + 2 * 56, 64 + 3 * 56
        struct.pack_into("<I", sample, data + 4, 6)
        struct.pack_into("<Q", sample, data + 40, 0x140)
        # Last nine initialized bytes of the writable segment followed
        # by zero-fill. The reply deliberately contains no TLS mapping.
        struct.pack_into("<II6Q", sample, tls, 7, 4, 0x2008, 0x402008, 0x402008, 9, 0x138, 8)
        used, expected = self.consume(sample, 0)
        self.assertEqual((used, len(expected)), (288, 84))
        self.assertEqual(struct.unpack_from("<5I", expected, 64), (0x402000, 8192, 17, 0x140, 6))
        for at, fmt, value in (
                (tls + 4, "I", 5), (tls + 4, "I", 6), (tls + 4, "I", 0),
                (tls + 8, "Q", 0x2000), (tls + 8, "Q", 0x1ff8),
                (tls + 16, "Q", 0x402000), (tls + 16, "Q", 0x401008),
                (tls + 8, "Q", 0x100002008), (tls + 16, "Q", 0x100402008),
                (tls + 32, "Q", 10), (tls + 32, "Q", 0x100000009),
                (tls + 40, "Q", 0), (tls + 40, "Q", 8), (tls + 40, "Q", 0x139),
                (tls + 40, "Q", 0x400001), (tls + 40, "Q", 0x100000138),
                (tls + 48, "Q", 0), (tls + 48, "Q", 3), (tls + 48, "Q", 8192),
                (data + 4, "I", 4), (data + 4, "I", 7),
                (64 + 4, "I", 6), (64 + 8, "Q", 4096), (64 + 32, "Q", 287)):
            bad = sample.copy()
            struct.pack_into("<" + fmt, bad, at, value)
            with self.subTest(at=at, value=value):
                self.assertEqual(self.consume(bad, 126), (288, b""))
        duplicate = sample.copy()
        duplicate[120:176] = duplicate[tls:tls + 56]
        self.assertEqual(self.consume(duplicate, 126), (288, b""))

    @unittest.skipUnless(shutil.which("gcc") and Path("/usr/lib/x86_64-linux-gnu/libc.a").is_file(),
                         "requires a local static x86-64 glibc toolchain")
    def test_static_glibc_main_reads_a_directory_and_uses_initialized_and_zeroed_tls(self):
        maker = runpy.run_path(str(HERE / "qemu-source-glibc.py"))
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            spec = maker["fixture"](root)
            used, reply = self.consume(spec.program, 0)
            self.assertEqual((used, len(reply)), (64 + 56 * spec.headers, 104))
            self.assertEqual(struct.unpack_from("<II", reply, 12), (spec.headers, 4))
            # Only the fixed C test we built here runs in this private directory.
            def run(name, status, output=b""):
                proc = subprocess.run(["./old", name], cwd=root, capture_output=True, timeout=5)
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (status, output, b""))

            run("sample", 0, spec.output)
            run("absent", 7)
            run("../sample", 2)
            (root / "alias").symlink_to("sample")
            run("alias", 8)
            self.assertEqual((root / "sample").read_bytes(), spec.data)
            self.assertEqual((root / "old").read_bytes(), spec.program)
            # Corrupt just the private test cookie in the initialized TLS
            # template to verify that main observes the bytes installed by libc.
            changed = bytearray(spec.program)
            rows = [struct.unpack_from("<II6Q", changed, 64 + 56 * i) for i in range(spec.headers)]
            tls, = (row for row in rows if row[0] == 7)
            tag = struct.pack("<Q", 0x751ed6fcd19c350a)
            at = changed.index(tag, tls[2], tls[2] + tls[5])
            changed[at] ^= 1
            (root / "old").write_bytes(changed)
            run("sample", 3)

    @unittest.skipUnless(shutil.which("gcc") and Path("/usr/lib/x86_64-linux-gnu/libc.a").is_file(),
                         "requires a local static x86-64 glibc toolchain")
    def test_static_pie_checks_dependencies_and_header_metadata_before_reply(self):
        maker = runpy.run_path(str(HERE / "qemu-source-glibc.py"))
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            spec = maker["fixture"](root, pie=True, require_prefix=True)
            self.assertGreaterEqual(spec.shifted[0], 1)
            self.assertGreater(spec.shifted[1] * 4096, spec.shifted[2])
            raw = spec.program
            used = 64 + 56 * spec.headers
            cursor, reply = self.consume(raw, 0)
            self.assertEqual((cursor, len(reply)), (used, 104))
            entry, = struct.unpack_from("<Q", raw, 24)
            self.assertEqual(struct.unpack_from("<8s4I", reply),
                             (b"ORBRNG\x01\x01", entry, spec.headers, 4, 1))
            rows = [(i, struct.unpack_from("<II6Q", raw, i)) for i in range(64, used, 56)]
            spans = [row for _, row in rows if row[0] == 1]
            for i, (_, flags, file, addr, _, size, memory, _) in enumerate(spans):
                self.assertEqual(struct.unpack_from("<5I", reply, 24 + 20 * i),
                                 (addr, file, size, memory, flags))
            # Only execute our original C fixture. All mutated inputs below
            # are data for the pinned decoder, never native commands.
            proc = subprocess.run(["./old", "sample"], cwd=root, capture_output=True, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, spec.output, b""))
            self.assertEqual((root / "sample").read_bytes(), spec.data)
            self.assertEqual((root / "old").read_bytes(), raw)

            (pos, table), = ((i, row) for i, row in rows if row[0] == 2)
            _, _, start, address, _, size, _, _ = table
            self.assertEqual(size, spec.metadata_bytes)
            note = next(i for i, row in rows if row[0] in (4, 0x6474e550))
            tags = {}
            for at in range(start, start + size, 16):
                tag, value = struct.unpack_from("<QQ", raw, at)
                tags[tag] = at
                if tag == 0:
                    break
            flags = tags[0x6ffffffb]
            end = tags[0]
            changes = [
                (pos, "I", 3), (pos + 4, "I", 4), (pos + 4, "I", 7),
                (pos + 8, "Q", start + 8), (pos + 16, "Q", address + 8),
                (pos + 32, "QQ", 0, 0), (pos + 32, "QQ", 3600, 3600),
                (pos + 32, "QQ", 33, 33), (pos + 40, "Q", size + 1),
                (pos + 48, "Q", 16), (pos + 8, "Q", 1 << 32 | start),
                (note, "I", 3), (note, "56s", raw[pos:pos + 56]),
                (flags + 8, "Q", 0), (flags + 8, "Q", 0x08000000 | 8),
                (start, "QQ", 0x6ffffffb, 0x08000000),
                (start, "QQ", 0, 0), (end + 8, "Q", 1),
                (tags[5] + 8, "Q", 1 << 32), (tags[5] + 8, "Q", 64),
                (tags[6] + 8, "Q", address), (tags[10] + 8, "Q", 0),
                (tags[11] + 8, "Q", 16),
            ]
            for tag, bad in ((7, 0), (8, 25), (9, 16), (12, address), (23, address),
                             (27, 1), (0x6ffffff9, 0xffffffff)):
                if tag in tags:
                    changes.append((tags[tag] + 8, "Q", bad))
            if end + 16 < start + size:
                changes.append((end + 16, "Q", 1))
            for tag in (1, 14, 15, 22, 0x6ffffefc, 0x6ffffefb, 0x7ffffffd,
                        0x7fffffff, 0x100000001, 38, 39, 40):
                changes.append((start, "Q", tag))
            changes.append((start, "QQ", 30, 4))  # DF_TEXTREL
            for at, fmt, *values in changes:
                changed = bytearray(raw)
                struct.pack_into("<" + fmt, changed, at, *values)
                with self.subTest(at=at, values=values):
                    self.assertEqual(self.consume(changed, 126), (used, b""))
            self.assertEqual(self.consume(raw[:start + size - 1], 126), (used, b""))

    @unittest.skipUnless(shutil.which("gcc") and Path("/lib64/ld-linux-x86-64.so.2").is_file(),
                         "requires an x86-64 glibc toolchain")
    def test_linked_libc_profile_checks_the_interpreter_dependency_and_versions(self):
        # Compile an independent glibc command. The tests run the pinned
        # reader only, never the dynamic command or any mutated executable.
        with tempfile.TemporaryDirectory() as root:
            program = Path(root, "inspect")
            source = b'#include <stdio.h>\nint main(void){return puts("linked") < 0;}\n'
            subprocess.run(["gcc", "-O2", "-fPIE", "-pie", "-Wl,-z,noexecstack",
                            "-o", program, "-x", "c", "-"], input=source, check=True)
            raw = program.read_bytes()
        headers, = struct.unpack_from("<H", raw, 56)
        used = 64 + 56 * headers
        rows = [(i, struct.unpack_from("<II6Q", raw, i)) for i in range(64, used, 56)]
        (at, dynamic), = ((i, row) for i, row in rows if row[0] == 2)
        (ip, interp), = ((i, row) for i, row in rows if row[0] == 3)
        phdr, = (i for i, row in rows if row[0] == 6)
        note = next(i for i, row in rows if row[0] in (4, 0x6474e550))
        values = {}
        for i in range(dynamic[2], dynamic[2] + dynamic[5], 16):
            tag, value = struct.unpack_from("<QQ", raw, i)
            if not tag:
                break
            values[tag] = (i, value)
        need, dep = values[1]
        strings = values[5][1]
        name = strings + dep
        versions, table = values[0x6ffffffe]
        total, = struct.unpack_from("<H", raw, table + 2)
        cursor, plan = self.consume(raw, 0)
        entry, = struct.unpack_from("<Q", raw, 24)
        spans = [row for _, row in rows if row[0] == 1]
        self.assertEqual(cursor, used)
        self.assertEqual(struct.unpack_from("<8s4I", plan),
                         (b"ORBRNG\x01\x01", entry, headers, len(spans), 2))
        self.assertEqual(len(plan), 24 + 20 * len(spans))
        for i, (_, flags, offset, addr, _, size, memory, _) in enumerate(spans):
            self.assertEqual(struct.unpack_from("<5I", plan, 24 + i * 20),
                             (addr, offset, size, memory, flags))
        changes = [
            (ip, "I", 0), (ip + 4, "I", 5), (ip + 8, "Q", 64),
            (ip + 16, "Q", interp[3] + 1), (ip + 32, "QQ", 27, 27),
            (ip + 48, "Q", 0), (ip + 8, "QQ", 1 << 32, 1 << 32),
            (interp[2], "B", 0), (interp[2] + 27, "B", 1),
            (note, "56s", raw[ip:ip + 56]), (note, "56s", raw[phdr:phdr + 56]),
            (phdr, "I", 0), (phdr + 16, "Q", 48), (phdr + 40, "Q", 0),
            (at, "I", 0), (need + 8, "Q", values[10][1] - 9), (name + 9, "B", 1),
            (name, "10s", b"libm.so.6\0"), (name, "10s", b"../libc.x\0"),
            (versions + 8, "Q", 64), (versions + 8, "Q", dynamic[3]),
            (values[0x6fffffff][0] + 8, "Q", 2), (values[0x6ffffff0][0] + 8, "Q", 65),
            (table, "H", 0), (table + 2, "H", 0), (table + 2, "H", 65),
            (table + 4, "I", dep + 1), (table + 8, "I", 0), (table + 12, "I", 16),
            (table + 24, "I", values[10][1]), (table + 16 * total + 12, "I", 16),
        ]
        for tag in (1, 14, 15, 22, 29, 0x6ffffefc, 0x6ffffefb, 0x7ffffffd, 0x7fffffff):
            changes.append((values[6][0], "Q", tag))
        for offset, fmt, *bad in changes:
            changed = bytearray(raw)
            struct.pack_into("<" + fmt, changed, offset, *bad)
            with self.subTest(at=offset, value=bad):
                self.assertEqual(self.consume(changed, 126), (used, b""))

    @unittest.skipUnless(shutil.which("gcc") and Path("/lib64/ld-linux-x86-64.so.2").is_file(),
                         "requires an x86-64 glibc toolchain")
    def test_catalog_never_accepts_a_path_duplicate_name_or_detached_version_group(self):
        # Only the pinned reader executes. Its output selects two numeric
        # IDs and never embeds a source pathname, symbol or library address.
        with tempfile.TemporaryDirectory() as root:
            program = Path(root, "math")
            source = b'#include <math.h>\nvolatile double x; int main(void){return sin(x)>0;}\n'
            subprocess.run(["gcc", "-O2", "-fPIE", "-pie", "-Wl,-z,noexecstack",
                            "-o", program, "-x", "c", "-", "-lm"], input=source, check=True)
            raw = program.read_bytes()
        headers, = struct.unpack_from("<H", raw, 56)
        used = 64 + 56 * headers
        rows = [struct.unpack_from("<II6Q", raw, i) for i in range(64, used, 56)]
        dynamic, = (row for row in rows if row[0] == 2)
        names, tags = {}, {}
        for i in range(dynamic[2], dynamic[2] + dynamic[5], 16):
            tag, value = struct.unpack_from("<QQ", raw, i)
            if tag == 1:
                names[value] = i
            tags[tag] = i, value
        dynstr, end = tags[5][1], tags[10][1]
        entries = {raw[dynstr + n:].split(b"\0", 1)[0]: n for n in names}
        self.assertEqual(set(entries), {b"libc.so.6", b"libm.so.6"})
        libc, libm = entries[b"libc.so.6"], entries[b"libm.so.6"]
        groups, n = tags[0x6fffffff]
        self.assertEqual(n, 2)
        versions, table = tags[0x6ffffffe]
        first, distance = struct.unpack_from("<I4xI", raw, table + 4)
        second = table + distance
        rela, boundary = tags[7]
        cursor, reply = self.consume(raw, 0)
        self.assertEqual(cursor, used)
        self.assertEqual(struct.unpack_from("<I", reply, 20), (3 | (1 | 1 << 4) << 8,))
        self.assertEqual(len(reply), 24 + 20 * sum(row[0] == 1 for row in rows))
        changes = [
            (names[libm] + 8, "Q", libc), (names[libc] + 8, "Q", libm),
            (names[libc] + 8, "Q", 0), (names[libm] + 8, "Q", end),
            (names[libc] + 8, "Q", 1 << 32 | libc), (names[libm] + 8, "Q", end - 9),
            (dynstr + libm, "10s", b"libc.so.6\0"), (dynstr + libc, "10s", b"libm.so.6\0"),
            (dynstr + libm, "10s", b"../libm.x\0"), (dynstr + libc + 9, "B", 1),
            (dynstr + end - 1, "B", 1), (tags[10][0] + 8, "Q", end + 4),
            (tags[0x6ffffff0][0] + 8, "Q", table), (versions + 8, "Q", boundary),
            (groups + 8, "Q", 0), (groups + 8, "Q", 1), (groups + 8, "Q", 3),
            (table, "H", 0), (table + 2, "H", 0), (table + 2, "H", 65),
            (table + 8, "I", 0), (table + 12, "I", 0), (table + 12, "I", distance + 16),
            (table + 24, "I", 0), (table + 24, "I", end), (second + 4, "I", first),
            (second + 4, "I", 1 << 31), (second + 12, "I", 16), (second + 2, "H", 64),
            (boundary - 4, "I", 16), (rela + 8, "Q", boundary - 8),
            (names[libc], "Q", 29), (names[libm], "Q", 15),
        ]
        for offset, fmt, bad in changes:
            changed = bytearray(raw)
            struct.pack_into("<" + fmt, changed, offset, bad)
            with self.subTest(at=offset, value=bad):
                self.assertEqual(self.consume(changed, 126), (used, b""))

    def test_truncated_dynamic_real_system_file_is_not_a_standalone_program(self):
        path = Path("/usr/bin/env")
        if not path.is_file():
            self.skipTest("no system env")
        header = path.read_bytes()[:4096]
        if not header.startswith(b"\x7fELF\x02\x01\x01") or header[16:18] != b"\x03\x00":
            self.skipTest("system env is not a PIE")
        count, = struct.unpack_from("<H", header, 56)
        self.assertEqual(self.consume(header, 126), (64 + 56 * count, b""))

    def test_short_inputs_untrusted_tags_and_wide_addresses_are_rejected(self):
        sample = SOURCE.read_bytes()
        for length in (0, 1, 63, 64, 65, 287):
            self.assertEqual(self.consume(sample[:length], 126)[0], length)
        for at, byte in ((0, 0), (4, 1), (5, 2), (6, 2), (7, 1), (8, 1), (16, 3),
                         (18, 3), (20, 0), (28, 1), (32, 65), (48, 1), (52, 63), (54, 48),
                         (56, 0), (56, 65), (64, 2), (64, 3), (64, 7), (64, 255),
                         (64 + 12, 1), (64 + 20, 1), (64 + 36, 1), (64 + 44, 1),
                         (64 + 48, 3), (64 + 56 + 9, 17), (64 + 56 + 50, 64), (64 + 3 * 56 + 4, 7)):
            data = bytearray(sample)
            data[at] = byte
            with self.subTest(at=at, byte=byte):
                self.assertLessEqual(self.consume(data, 126)[0], 288)


if __name__ == "__main__":
    unittest.main()
