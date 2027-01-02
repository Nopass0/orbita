"""A signed child cannot run during selection, review or installation."""
from contextlib import redirect_stdout
import io
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    probe = runpy.run_path(str(Path(__file__).with_name("qemu-apk-courier.py")))
finally:
    sys.path.pop(0)


def verify(arm, events, phase):
    lines = (["Orbita Phone ARM64 EL1", probe["trace"].arm_fixture.READY]
             if arm else ["UEFI entry reached", "android offloaded to AP worker 0"])
    for pid, (code, calls, steps) in enumerate(events, 8):
        record = f"code={code} calls={calls} steps={steps}"
        lines.append(f"ARM64 APK EL0 {record}" if arm else
                     f"native: Android ring3 pid={pid} {record} elapsed_ms=7")
    with redirect_stdout(io.StringIO()):
        probe["audit"]("\r\n".join([*lines, ""]), arm, phase)


class Courier(unittest.TestCase):
    def test_every_transition_has_a_fixed_event_count_and_owner(self):
        for arm in (True, False):
            events = [(4168 if i < 11 else 1840, calls, work)
                      for i, (calls, work) in enumerate(probe["CALLS"])]
            for phase, end in probe["PREFIX"].items():
                verify(arm, events[:end], phase)
                for bad in (events[:end-1], events[:end] + [events[11]],
                            events[:end-1] + [(events[end-1][0] + 4, *events[end-1][1:])]):
                    with self.subTest(arm=arm, phase=phase), self.assertRaises((RuntimeError, ValueError)):
                        verify(arm, bad, phase)
            with self.assertRaises((RuntimeError, ValueError)):
                verify(arm, [(4168, c, s) for _, c, s in events], "decrement")
            with self.assertRaises((RuntimeError, ValueError)):
                verify(arm, events[:5] + [(4168, 53, 75)] + events[6:], "decrement")
