"""Portable tests of the host tool policy used by the Rust std packager."""
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import Mock

TOOLS = runpy.run_path(str(Path(__file__).with_name("build-std-app.py")))
resolve = TOOLS["resolve_compiler"]
start = TOOLS["start_tool"]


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
