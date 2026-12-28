"""Ensure shell commands reach Orbita unchanged through QMP."""
from pathlib import Path
import unittest
from unittest.mock import Mock, patch

from gui_fixture import actions


class Keyboard(unittest.TestCase):
    @patch("gui_fixture.time.sleep")
    def test_case_sensitive_path(self, _sleep):
        qmp = Mock()
        _, command, _, _ = actions(qmp, Path("."), Path("."), None, "test")
        command("ls T-D1/a.b: > x")
        events = []
        for action in qmp.call.call_args_list:
            self.assertEqual(action.args, ("send-key",))
            keys = action.kwargs["keys"]
            self.assertTrue(all(key["type"] == "qcode" for key in keys))
            events.append("+".join(key["data"] for key in keys))
        self.assertEqual(events, [
            "l", "s", "spc", "shift+t", "minus", "shift+d", "1", "slash", "a",
            "dot", "b", "shift+semicolon", "spc", "shift+dot", "spc", "x", "ret",
        ])


if __name__ == "__main__":
    unittest.main()
