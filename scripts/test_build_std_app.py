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
                         and all(shutil.which(tool) for tool in ("cc", "ld", "nm")),
                         "requires x86-64 ELF tools")
    def test_cached_runtime_stays_outside_preemptible_code(self):
        with tempfile.TemporaryDirectory(prefix="std fixture ") as tmp:
            root = Path(tmp)
            cc = [shutil.which("cc"), "-ffreestanding", "-ffunction-sections", "-c"]
            sdk = root / "runtime.c"
            sdk.write_text("void orb_thread_quantum(void) {}\n"
                           "void orb_switch(void) {}\nvoid thrd_yield(void) {}\n")
            objects = TOOLS["runtime_objects"](root, cc, [sdk], [])
            self.assertEqual(objects, TOOLS["runtime_objects"](root, cc, [sdk], []))
            app = root / "app.c"
            app.write_text("void orb_main(void) {}\n")
            subprocess.run([*cc, app, "-o", root / "app.o"], check=True)
            elf = root / "app.elf"
            link = ["ld", "-T", TOOLS["PORT"] / "app.ld", "-o", elf, root / "app.o"]
            subprocess.run([*link, *objects], check=True)
            symbols = {name: int(value, 16) for value, _, name in
                       (row.split() for row in subprocess.check_output(["nm", elf], text=True).splitlines())}
            begin, end = symbols["__orb_preempt_start"], symbols["__orb_preempt_end"]
            self.assertTrue(begin <= symbols["orb_main"] < end)
            for name in ("orb_thread_quantum", "orb_switch", "thrd_yield"):
                self.assertLess(symbols[name], begin)
            legacy = root / "0-runtime.o"
            shutil.copyfile(objects[0], legacy)
            rejected = subprocess.run([*link, legacy], capture_output=True, text=True)
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn("timer handler and scheduler", rejected.stderr)

    def image(self):
        image = bytearray(192)
        image[:6] = b"\x7fELF\x02\x01"
        struct.pack_into("<QQ", image, 24, 0x10000000, 64)
        struct.pack_into("<HH", image, 54, 56, 2)
        struct.pack_into("<II6Q", image, 64, 1, 5, 176, 0x10000000, 0x10000000, 16, 16, 16)
        struct.pack_into("<II6Q", image, 120, 1, 6, 0, 0x10300000, 0x10300000, 0, 0x400000, 4096)
        return image

    def test_extended_layout(self):
        TOOLS["check_layout"](self.image())
        large = self.image()
        struct.pack_into("<Q", large, 120 + 40, 12 * 1024 * 1024)
        TOOLS["check_layout"](large)

    def test_heap_moves_after_code_and_bss_without_consuming_stack(self):
        for megs in range(4, 15):
            image = self.image()
            code = megs * 0x100000
            addr = 0x10000000 + code
            struct.pack_into("<QQ", image, 120 + 16, addr, addr)
            struct.pack_into("<Q", image, 120 + 40, 0x10F00000 - addr)
            struct.pack_into("<Q", image, 64 + 40, code)
            TOOLS["check_layout"](image)
            for field, value in ((64 + 40, code + 1), (120 + 40, 0x11000000 - addr),
                                 (120 + 24, addr + 1), (64 + 4, 4)):
                invalid = image.copy()
                struct.pack_into("<Q", invalid, field, value)
                with self.assertRaises(ValueError):
                    TOOLS["check_layout"](invalid)

    def test_wrong_heap_entry_and_truncated_images(self):
        for field, value in [(24, 0x10300000), (64 + 40, 0x300001), (120 + 40, 0x200000)]:
            image = self.image()
            struct.pack_into("<Q", image, field, value)
            with self.assertRaises(ValueError):
                TOOLS["check_layout"](image)
        for size in (0, 60, 175, 191):
            with self.assertRaises(ValueError):
                TOOLS["check_layout"](self.image()[:size])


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
