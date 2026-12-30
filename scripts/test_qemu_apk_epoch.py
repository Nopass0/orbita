"""Check the offline Epoch trace parser with synthetic masks, without launching code."""
from contextlib import redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

from test_qemu_apk_defaults import review_card
from test_qemu_apk_members import log
from test_qemu_apk_timepiece import sample as centered

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-epoch.py")))
origin = runpy.run_path(str(Path(__file__).with_name("qemu-apk-origin.py")))
trace = case["trace"]


def sample(*, width, y=524, offset=0):
    return centered(width=width, y=y, offset=44 - (480 - width) // 2 + offset)


class Epoch(unittest.TestCase):
    def test_static_text_rejects_centered_and_misaligned_button_captions(self):
        for probe, width in ((case, 110), (origin, 96)):
            for frame in (centered(width=width), sample(width=width, offset=8)):
                self.assertIsNone(probe["visible"](frame, "notice", probe["PASS"], {}))


    def test_pinned_provider_and_matching_second_label(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as contents:
            dex = contents.read("classes.dex")
            for name in (b"currentTimeMillis", b"elapsedRealtime", b"uptimeMillis", b"ClockSample;",
                         b"AtomicBoolean;", b"EpochProvider;", b"<clinit>", case["PASS"].encode()):
                self.assertIn(name, dex)
        visible = case["visible"]
        initial = sample(width=110)
        first = visible(initial, "notice", case["PASS"], {})
        self.assertIsNotNone(first)
        self.assertEqual(visible(initial, "notice", case["PASS"], first), first)
        for pixels in (initial[:-1], sample(width=70), sample(width=110, y=459),
                       sample(width=110, offset=1)):
            self.assertIsNone(visible(pixels, "notice", case["PASS"], first))
        self.assertIsNone(visible(initial, "notice", "Restored", {}))

    def test_origin_needs_provider_info_and_a_distinct_label(self):
        apk = origin["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), origin["SHA256"])
        with ZipFile(apk) as contents:
            dex = contents.read("classes.dex")
            for name in (b"ProviderInfo;", b"authority", b"attachInfo", b"dev.orbita.origin.missing",
                         b"IllegalStateException;", b"NullPointerException;", origin["PASS"].encode()):
                self.assertIn(name, dex)
        self.assertIsNone(origin["visible"](sample(width=110), "notice", origin["PASS"], {}))

    def test_reopen_requires_new_provider_and_both_activity_events(self):
        self.reopen(case, (33, 44), 110)
        self.reopen(origin, (42, 55), 96)

    def reopen(self, case, start, width):
        source = case["APK"].read_bytes()
        events = (start, (2, 2), (7, 9)) * 2
        with TemporaryDirectory() as folder:
            for arm in (False, True):
                phone = Mock(out=Path(folder))
                disk = {case["SOURCE"]: source}
                count = [0]
                phone.log.read_text.side_effect = lambda **_: log(arm, events[:count[0]])

                def frame(name, ready):
                    if name == "installed":
                        disk[case["SAVED"]] = source
                        return review_card(False)
                    if name == "reopened-review":
                        self.assertTrue(ready(review_card(True)))
                        return review_card(True)
                    pixels = sample(width=width)
                    self.assertFalse(ready(pixels))
                    count[0] += 2
                    self.assertFalse(ready(pixels))
                    count[0] += 1
                    self.assertTrue(ready(pixels))
                    return pixels

                phone.frame.side_effect = frame
                with patch.dict(trace.android, review=Mock(return_value=bytes(480 * 1040 * 3))), \
                        patch.object(trace, "tap") as tap, redirect_stdout(io.StringIO()):
                    case["exercise"](phone, disk.get, Mock(), source, arm=arm)
                self.assertEqual([c.args[2] for c in tap.call_args_list], [944, 944, 90, 194, 944])
                report = json.loads((phone.out / "result.json").read_text())
                self.assertEqual(report["event_count"], 6)
                for wrong in (events[:3], events[:3] + events[4:],
                              events[:3] + ((start[0], start[1] - 1),) + events[4:]):
                    with self.assertRaises(RuntimeError), redirect_stdout(io.StringIO()):
                        trace.audit(log(arm, wrong), arm, events)
