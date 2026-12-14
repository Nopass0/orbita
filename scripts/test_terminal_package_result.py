"""Test serial accounting separately from running a guest."""
from pathlib import Path
import runpy
import unittest

result = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))["terminal_package_result"]
NAME = "terminal-session-probe"
PREFIX = "[app] terminal session probe: "
DETAIL = "[app] expected a regular transcript file"
EXIT = f"Orbita OS: app {NAME} exited with code 1"


class TerminalPackageResult(unittest.TestCase):
    def check_records(self, *lines):
        return result("\r\n".join((*lines, "")), NAME, (PREFIX, DETAIL), 1)

    def test_split_diagnostic_then_exit(self):
        self.assertTrue(self.check_records(PREFIX, DETAIL, "[app] ", "[app] exit ring3 code=1", EXIT))

    def test_waits_for_a_complete_exit_record(self):
        self.assertFalse(result("\r\n".join((PREFIX, DETAIL, EXIT)), NAME, (PREFIX, DETAIL), 1))

    def test_rejects_false_evidence(self):
        for lines, reason in (
            ((PREFIX, DETAIL, EXIT.replace("code 1", "code 0")), "unexpected exit"),
            ((DETAIL, PREFIX, EXIT), "out of order"),
            ((PREFIX, EXIT, DETAIL), "out of order"),
            ((PREFIX, DETAIL, DETAIL, EXIT), "duplicate output"),
            ((PREFIX, EXIT), "missing or duplicate"),
            ((PREFIX, DETAIL, "[app] zxorbita-workflow", EXIT), "fixture content"),
            ((PREFIX, DETAIL, EXIT, EXIT), "unexpected exit"),
            ((PREFIX, DETAIL, "PANIC: guest", EXIT), "guest failed"),
        ):
            with self.subTest(lines=lines), self.assertRaisesRegex(RuntimeError, reason):
                self.check_records(*lines)

    def test_trimmed_row_is_forbidden_even_on_success(self):
        log = f"[app] older\n[app] recent\nOrbita OS: app {NAME} exited with code 0\n"
        with self.assertRaisesRegex(RuntimeError, "fixture content"):
            result(log, NAME, ("[app] recent",), 0, forbidden=("[app] older",))

    def test_success_and_usage_are_distinct(self):
        cases = (
            ("[app] zxorbita-workflow", 0),
            ("[app] usage: terminal-session-probe [preview FILE]", 2),
        )
        for expected, status in cases:
            log = f"{expected}\nOrbita OS: app {NAME} exited with code {status}\n"
            with self.subTest(exit_code=status):
                self.assertTrue(result(log, NAME, (expected,), status))
