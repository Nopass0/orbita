"""Release command evidence from a clean terminal and persisted files."""
from pathlib import Path
from types import SimpleNamespace
import unittest
import tempfile
from unittest.mock import Mock, call, patch

import source_console as console


LOG = "UEFI entry reached\nOrbita OS: gui first frame (software)\n"


class ReleaseCommand(unittest.TestCase):
    def test_one_ordinary_boot(self):
        console.check_log(LOG)
        for log in ("", LOG * 2, "UEFI entry reached", LOG + "PANIC: test",
                    LOG + "native: source reader_pid=1", LOG + "native: Linux ring3",
                    LOG + "v2-stack: pid=2", LOG + "shell-clock: direct"):
            with self.subTest(log=log), self.assertRaises(ValueError):
                console.check_log(log)

    def test_exact_vendor_input_and_opaque_placement(self):
        with tempfile.TemporaryDirectory() as directory:
            volume = Path(directory) / "volume"
            volume.mkdir()
            path = volume.parent / "cat"
            data = b"untouched program"
            pin = (len(data), console.sha256(data).hexdigest(), console.SAMPLE)
            with patch.dict(console.COREUTILS, cat=pin):
                for bad in (data[:-1], data + b"!", data[::-1]):
                    path.write_bytes(bad)
                    with self.assertRaises(ValueError):
                        console.debian_fixture(path.parent, "cat", volume)
                path.write_bytes(data)
                (path.parent / "target").write_bytes(data)
                path.unlink()
                path.symlink_to("target")
                with self.assertRaises(ValueError):
                    console.debian_fixture(path.parent, "cat", volume)
                self.assertEqual(list(volume.iterdir()), [])
                path.unlink()
                path.write_bytes(data)
                case = console.debian_fixture(path.parent, "cat", volume)
                self.assertEqual((volume / "old").read_bytes(), data)
                self.assertEqual((volume / "sample").read_bytes(), case.output)
                self.assertEqual(case.name, "gnu-cat")
                with self.assertRaises(FileExistsError):
                    console.debian_fixture(path.parent, "cat", volume)

    def test_no_mixed_sources(self):
        for directory, gnu, sbase in [(None, "cat", None), (".", None, None), (".", "cat", "wc")]:
            args = SimpleNamespace(debian_dir=directory, gnu=gnu, sbase=sbase, out=Mock())
            args.out.exists.return_value = False
            with self.subTest(args=args), self.assertRaises(ValueError):
                console.main(args)

    def test_refusal_must_not_pass_as_output_or_run_chmod(self):
        case = console.GnuCommand("gnu-cksum", b"original", b"input", None)
        for status, log, good in [(b"1\n", LOG, True), (b"0", LOG, False),
                                  (b"1", LOG + "source-linked: pid=2", False),
                                  (b"1", LOG + "native: linked command", False),
                                  (b"1", "unexpected prefix" + LOG, False)]:
            command, capture, persisted, serial = Mock(), Mock(), Mock(), Mock()
            persisted.return_value = status
            serial.read_text.return_value = log
            prepare = Mock(return_value=(command, capture, persisted, serial, LOG))
            with self.subTest(status=status, log=log), patch.dict(console.SBASE["DRIVER"], authorize=prepare):
                if not good:
                    with self.assertRaises(ValueError):
                        console.exercise(None, None, None, None, case=case)
                    continue
                console.exercise(None, None, None, None, case=case)
                self.assertEqual(command.call_args_list, [call("./old sample"), call("echo $? > refused")])
                capture.assert_called_once_with("refused")
                self.assertEqual(persisted.call_args_list, [
                    call("refused"), call("sample", case.data), call("old", case.program)])

    def exercise(self, **changes):
        case = SimpleNamespace(name="sbase-cksum", program=b"program", data=b"Orbita copy\n",
                               output=b"2338217840 12 sample\n")
        files = dict(status=b"0\n", answer=case.output, old=case.program, sample=case.data,
                     revoke=b"0", denied=b"1", restore=b"0", second=b"0", again=case.output)
        files.update(changes)

        def read(name, expected=None):
            if expected is not None and files[name] != expected:
                raise ValueError("wrong bytes on disk")
            return files[name]

        command, capture, serial = Mock(), Mock(), Mock()
        serial.read_text.return_value = LOG + "vfs sync wrote 1\n"
        prepare = Mock(return_value=(command, capture, read, serial, LOG))
        with patch.dict(console.SBASE["DRIVER"], authorize=prepare):
            console.exercise(None, Path("out"), Path("root"), Path("verifier"), case=case)
        self.assertTrue(prepare.call_args.kwargs["first_command"])
        self.assertEqual(command.call_args_list[0], call("./old sample > answer"))
        self.assertEqual([c.args[0] for c in command.call_args_list if c.args[0].startswith("chmod")],
                         ["chmod 600 old", "chmod 700 old"])
        self.assertEqual(capture.call_args_list, [call("sbase-cksum"), call("revoked"), call("restored")])

    def test_no_preparation_and_real_file_validation(self):
        self.exercise()
        for name in ("status", "old", "sample", "answer", "revoke", "denied", "restore", "second", "again"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                self.exercise(**{name: b"incorrect"})


if __name__ == "__main__":
    unittest.main()
