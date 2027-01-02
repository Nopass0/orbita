"""Release command evidence from a clean terminal and persisted files."""
from pathlib import Path
from types import SimpleNamespace
import unittest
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
