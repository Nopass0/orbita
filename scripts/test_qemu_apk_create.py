"""Exercise only the signed fixture and parser. No guest or APK execution."""
from io import BytesIO
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    probe = runpy.run_path(str(HERE / "qemu-apk-create.py"))
finally:
    sys.path.pop(0)


def trace(arm, opens=2):
    if arm:
        lines = ["Orbita Phone ARM64 EL1", probe["arm_fixture"].READY]
    else:
        lines = ["UEFI entry reached", "android offloaded to AP worker"]
    lines.append("APK prologue refused File unavailable in this home")
    for pid in range(7, 7 + opens):
        lines.append("ARM64 APK EL0 code=844 calls=16 steps=16" if arm else
                     f"native: Android ring3 pid={pid} code=585 calls=16 steps=16 elapsed_ms=6")
        lines.extend("APK prologue " + line for line in probe["expected"](arm))
    return lines


class Create(unittest.TestCase):
    def test_complete_signed_dual_dex_input(self):
        data = probe["verified_input"]()
        self.assertEqual(len(data), 12615)
        with ZipFile(BytesIO(data)) as apk:
            self.assertEqual(sorted(n for n in apk.namelist() if n.endswith(".dex")),
                             ["classes.dex", "classes2.dex"])
            self.assertIsNone(apk.testzip())
        with patch.object(Path, "read_bytes", return_value=data[:-1] + bytes([data[-1] ^ 1])):
            with self.assertRaisesRegex(RuntimeError, "digest"):
                probe["verified_input"]()

    def test_refusal_and_two_separate_events(self):
        for arm in (False, True):
            for count in (0, 1, 2):
                text = "\n".join(trace(arm, count))
                result = probe["validate"](text, arm, count)
                self.assertEqual(result["events"], count)
                self.assertEqual(result["code_bytes"], 844 if arm else 585)
                self.assertEqual(result["methods_per_open"], 5)
                self.assertEqual(result["services_per_open"], 16)
                with self.assertRaises((RuntimeError, ValueError)):
                    probe["validate"](text, arm, (count + 1) % 3)

    def test_reject_missing_and_reordered_events_or_reports(self):
        for arm in (False, True):
            lines = trace(arm)
            for i in range(len(lines)):
                with self.subTest(arm=arm, removed=i), self.assertRaises((RuntimeError, ValueError)):
                    probe["validate"]("\n".join(lines[:i] + lines[i+1:]), arm, 2)
            for i in range(2, len(lines) - 1):
                altered = lines.copy()
                altered[i], altered[i + 1] = altered[i + 1], altered[i]
                with self.subTest(arm=arm, moved=i), self.assertRaises((RuntimeError, ValueError)):
                    probe["validate"]("\n".join(altered), arm, 2)

    def test_reject_altered_or_mixed_traces(self):
        for arm in (False, True):
            text = "\n".join(trace(arm))
            for old, new in [
                ("code=844" if arm else "code=585", "code=580"),
                ("calls=16", "calls=15"), ("steps=16", "steps=17"),
                ("method=13", "method=12"), ("offset=0x2f8", "offset=0x2fa"),
                ("completed=5", "completed=4"), ("uid=1000", "uid=0"),
                ("files=2", "files=1"), ("returned.", "threw."),
                (probe["HASH"], "0"*64), (probe["CERT"], "1"*64),
                ("guard=ok" if arm else "pid=8", "guard=no" if arm else "pid=7"),
            ]:
                self.assertIn(old, text)
                with self.subTest(arm=arm, old=old), self.assertRaises((RuntimeError, ValueError)):
                    probe["validate"](text.replace(old, new, 1), arm, 2)
            for line in ("PANIC:", "ARM64 fault", "disk error", "flushed=false",
                         trace(arm)[0], trace(not arm)[0], trace(not arm)[3],
                         trace(arm)[2], trace(arm)[3], trace(arm)[-1]):
                with self.subTest(arm=arm, line=line), self.assertRaises((RuntimeError, ValueError)):
                    probe["validate"](text + "\n" + line, arm, 2)


if __name__ == "__main__":
    unittest.main()
