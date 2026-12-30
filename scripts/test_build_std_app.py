"""Portable tests of the host tool policy used by the Rust std packager."""
from pathlib import Path
import platform
import runpy
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock

TOOLS = runpy.run_path(str(Path(__file__).with_name("build-std-app.py")))
resolve = TOOLS["resolve_compiler"]
start = TOOLS["start_tool"]


class ApplicationEnvTests(unittest.TestCase):
    def test_ci_warnings_keep_orbita_entropy_backend(self):
        parent = {"RUSTFLAGS": "-D warnings"}
        env = TOOLS["application_env"](parent, "lib")
        self.assertEqual(env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f"),
                         ["-D", "warnings", "--cfg", 'getrandom_backend="custom"'])
        self.assertEqual(parent, {"RUSTFLAGS": "-D warnings"})

    def test_encoded_flags_take_priority_and_keep_argument_boundaries(self):
        flags = '-Lpath with spaces\x1f--cfg\x1fgetrandom_backend="custom"'
        env = TOOLS["application_env"]({"CARGO_ENCODED_RUSTFLAGS": flags, "RUSTFLAGS": "-A warnings"}, "lib")
        self.assertEqual(env["CARGO_ENCODED_RUSTFLAGS"], flags)

    def test_browser_and_elf_always_require_the_sdk_provider(self):
        # Launching by absolute path from another directory also works.
        settings = TOOLS["application_env"]({}, "lib", require_kernel_rng=True)
        self.assertEqual(settings["CARGO_ENCODED_RUSTFLAGS"].split("\x1f"),
                         ["--cfg", 'getrandom_backend="custom"'])
        for flags in ('--cfg=getrandom_backend="rdrand"', '--cfg getrandom_backend="rdrand"'):
            with self.assertRaisesRegex(ValueError, "kernel getrandom"):
                TOOLS["application_env"]({"RUSTFLAGS": flags}, "lib", require_kernel_rng=True)

    def test_use_project_config_in_normal_builds(self):
        self.assertNotIn("CARGO_ENCODED_RUSTFLAGS", TOOLS["application_env"]({}, "lib"))


class LayoutTests(unittest.TestCase):
    @unittest.skipUnless(sys.platform == "linux" and platform.machine() == "x86_64"
                         and all(shutil.which(tool) for tool in ("cc", "ld")),
                         "requires an x86-64 compiler and linker")
    def test_cached_runtime_stays_outside_preemptible_code(self):
        with tempfile.TemporaryDirectory(prefix="std fixture ") as tmp:
            root = Path(tmp)
            cc = [shutil.which("cc"), "-ffreestanding", "-ffunction-sections", "-fno-pie", "-c"]
            sdk = root / "runtime.c"
            sdk.write_text("void orb_thread_quantum(void) {}\n"
                           "void orb_switch(void) {}\nvoid thrd_yield(void) {}\n")
            objects = TOOLS["runtime_objects"](root, cc, [sdk], [])
            self.assertEqual(objects, TOOLS["runtime_objects"](root, cc, [sdk], []))
            app = root / "app.c"
            # Embed the resolved addresses in initialized data. The output
            # contains no toolchain symbol table or separate executable.
            app.write_text("void orb_main(void) {}\n"
                           "extern char __orb_preempt_start, __orb_preempt_end;\n"
                           "extern void orb_thread_quantum(void), orb_switch(void), thrd_yield(void);\n"
                           "void *addresses[]={&__orb_preempt_start,&__orb_preempt_end,orb_main,"
                           "orb_thread_quantum,orb_switch,thrd_yield};\n"
                           "char scratch[262144];\n")
            subprocess.run([*cc, app, "-o", root / "app.o"], check=True)
            output = root / "app.orbimg"
            flags = TOOLS["image_link_args"](TOOLS["PORT"] / "app.ld")
            link = ["ld", *(f.removeprefix("-Clink-arg=") for f in flags), "-o", output, root / "app.o"]
            subprocess.run([*link, *objects], check=True)
            image = output.read_bytes()
            TOOLS["check_layout"](image)
            entry = struct.unpack_from("<I", image, 8)[0]
            offset, stored, total = struct.unpack_from("<3I", image, 32)
            begin, end, main, *runtime = struct.unpack_from("<6Q", image, 64 + offset)
            self.assertEqual(main, entry + 0x10000000)
            self.assertTrue(begin <= main < end)
            for address in runtime:
                self.assertLess(address, begin)
            # Do not append an artificial byte before a naturally aligned BSS.
            self.assertEqual(stored, 6 * 8)
            self.assertGreaterEqual(total - stored, 262144)
            self.assertEqual(len(image), 64 + offset + stored)
            legacy = root / "0-runtime.o"
            shutil.copyfile(objects[0], legacy)
            rejected = subprocess.run([*link, legacy], capture_output=True, text=True)
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn("timer handler and scheduler", rejected.stderr)

    def test_script_contents_invalidate_only_the_final_link_arguments(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "app.ld"
            source.write_bytes(b"layout 1")
            first = TOOLS["image_link_args"](source)
            self.assertEqual(first, TOOLS["image_link_args"](source))
            source.write_bytes(b"layout 2")
            self.assertNotEqual(first, TOOLS["image_link_args"](source))

    def image(self):
        return bytearray(b"ORBIMG\x01\x01" + struct.pack(
            "<14I", 32, 3, 0, 4096, 4096, 5, 4096, 8, 64, 6, 0x300000, 0, 0x400000, 6
        ) + bytes(4096 + 8))

    def test_extended_layout(self):
        TOOLS["check_layout"](self.image())
        large = self.image()
        struct.pack_into("<I", large, 56, 12 * 1024 * 1024)
        TOOLS["check_layout"](large)

    def test_heap_moves_after_code_and_bss_without_consuming_stack(self):
        for megs in range(4, 15):
            image = self.image()
            addr = megs * 0x100000
            struct.pack_into("<I", image, 40, addr - 4096)
            struct.pack_into("<I", image, 48, addr)
            struct.pack_into("<I", image, 56, 0xf00000 - addr)
            TOOLS["check_layout"](image)
            for field, value in ((40, addr - 4095), (56, 0x1000000 - addr), (48, addr + 1), (28, 4)):
                invalid = image.copy()
                struct.pack_into("<I", invalid, field, value)
                with self.assertRaises(ValueError):
                    TOOLS["check_layout"](invalid)

    def test_wrong_regions_entry_and_truncated_images(self):
        for field, value in ((0, 0x464c457f), (4, 0), (8, 4096), (12, 4), (16, 1), (20, 4095),
                             (24, 4097), (28, 7), (32, 4095), (36, 7), (40, 2), (44, 4),
                             (48, 0x200000), (52, 1), (56, 0), (60, 5)):
            image = self.image()
            struct.pack_into("<I", image, field, value)
            with self.subTest(field=field), self.assertRaises(ValueError):
                TOOLS["check_layout"](image)
        for size in (0, 7, 15, 63, 64, 65, len(self.image()) - 1):
            with self.assertRaises(ValueError):
                TOOLS["check_layout"](self.image()[:size])
        with self.assertRaises(ValueError):
            TOOLS["check_layout"](self.image() + b"extra")


class CompilerTests(unittest.TestCase):
    def test_explicit_executable_with_spaces_wins(self):
        executable = r"C:\My Tools\LLVM\bin\clang.exe"
        which = Mock(return_value=executable)
        file = Mock(side_effect=AssertionError("must not search defaults"))
        self.assertEqual(resolve({"ORBITA_CC": executable}, "win32", which=which, is_file=file),
                         executable)
        which.assert_called_once_with(executable)

    def test_invalid_and_empty_overrides_do_not_fall_back(self):
        for bad in ("", "removed-clang.exe"):
            with self.subTest(override=bad):
                which = Mock(return_value=None)
                file = Mock(side_effect=AssertionError("override must not fall back"))
                with self.assertRaisesRegex(ValueError, "ORBITA_CC=.*not a usable executable"):
                    resolve({"ORBITA_CC": bad}, "win32", which=which, is_file=file)
                if bad:
                    which.assert_called_once_with(bad)
                else:
                    which.assert_not_called()

    def test_windows_finds_installed_llvm_without_path(self):
        with tempfile.TemporaryDirectory(prefix="Program Files ") as temp:
            root = Path(temp)
            native = root / "Native"
            x86 = root / "32-bit"
            clang = native / "LLVM" / "bin" / "clang.exe"
            clang.parent.mkdir(parents=True)
            clang.touch()
            env = {"ProgramW6432": str(native), "ProgramFiles": str(x86)}
            which = Mock(return_value=None)
            self.assertEqual(resolve(env, "win32", which=which), str(clang))
            which.assert_called_once_with("clang.exe")

    def test_windows_missing_compiler_reports_remedy(self):
        with self.assertRaisesRegex(ValueError, "clang.exe.*Install LLVM.*ORBITA_CC"):
            resolve({}, "win32", which=lambda _: None)

    def test_unix_defaults_remain_cc_or_clang(self):
        self.assertEqual(resolve({}, "linux", which=lambda x: f"/usr/bin/{x}"), "/usr/bin/cc")
        self.assertEqual(resolve({}, "darwin", which=lambda x: f"/usr/bin/{x}"), "/usr/bin/clang")

    def test_missing_child_reports_which_process_and_stage(self):
        operation = Mock(side_effect=FileNotFoundError(2, "not found"))
        with self.assertRaisesRegex(ValueError, "patch rust-src.*git.*not found"):
            start(operation, ["git", "apply"], stage="patch rust-src", check=True)
        operation.assert_called_once_with(["git", "apply"], check=True)


if __name__ == "__main__":
    unittest.main()
