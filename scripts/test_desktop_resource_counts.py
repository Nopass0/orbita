import contextlib
import io
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch

import desktop_resource_counts as resources

JOB = {"pid": 3, "mount_ms": 1}
ROW = ("usb-resource: pid=3 opened=2 used=1 opens=2 read=0 mapped=16393 first=1 first_bytes=8195"
       " repeat=1 repeat_bytes=8195 partial=1 partial_bytes=3 first_io=4099 repeat_io=4099\r\n")


class ResourceCounts(unittest.TestCase):
    def test_retention_requires_resources_and_cannot_change_paired_builds(self):
        path = str(Path(__file__).with_name("qemu-desktop-release.py"))
        base = [path, "--out", "unused", "--app", "discord", "--retain-resources"]
        for options in ([], ["--resources", "--paired-efi", "B.efi"],
                        ["--resources", "--resource-pair"]):
            errors = io.StringIO()
            with self.subTest(options=options), patch.object(sys, "argv", base+options), \
                    contextlib.redirect_stderr(errors), self.assertRaises(SystemExit) as error:
                runpy.run_path(path, run_name="__main__")
            self.assertEqual(error.exception.code, 2)
            self.assertIn("--retain-resources requires --resources and a single EFI", errors.getvalue())

    def test_single_efi_receipt_and_profile_are_selected_together(self):
        path = Path(__file__).resolve().parents[1] / ".github/workflows/desktop-release.yml"
        text = path.read_text()
        self.assertIn("inputs.resources && inputs.resource_table && inputs.reexec && "
                      "!inputs.reuse_pair && !inputs.resource_pair", text)
        gate = 'if [[ "$RETAIN_RESOURCES" == true ]]; then '
        profile = text.split(gate.rstrip() + "\n", 1)[1].split('if [[ "${{ inputs.resource_table }}"', 1)[0]
        self.assertIn('if [[ "${{ inputs.verified_reads }}" == default ]]; then', profile)
        normal, measured = profile.split("else")
        self.assertIn('features+=,desktop-usb-apps', normal)
        self.assertIn('features+=,desktop-app-data', measured)
        self.assertNotIn('desktop-usb-apps', measured)
        self.assertNotIn('desktop-sha-admission', measured)
        self.assertIn(gate + 'options+=(--retain-resources); fi', text)

    def test_no_second_body_read_only_on_a_retaining_loader(self):
        retained = ROW.replace("repeat_io=4099", "repeat_io=0")
        self.assertEqual(resources.parse("", retained, JOB, retained=True)["repeat"], 1)
        with self.assertRaises(ValueError):
            resources.parse("", retained, JOB)
        with self.assertRaises(ValueError):
            resources.parse("", ROW, JOB, retained=True)

    def test_numeric_summary_is_distinct_from_no_observation(self):
        probe = resources.parse
        self.assertIsNone(probe("boot", "boot\n", JOB))
        out = probe("boot\n", "boot\n" + ROW + "another line", JOB)
        self.assertEqual(tuple(out), resources.KEYS)
        self.assertEqual((out["repeat"], out["repeat_io"]), (1, 4099))
        empty = "usb-resource: pid=3" + "".join(f" {k}=0" for k in resources.KEYS[1:]) + "\n"
        self.assertEqual(probe("", empty, JOB)["mapped"], 0)
        served = empty.replace("opens=0", "opens=1").replace("opened=0", "opened=1").replace(
            "used=0", "used=1").replace("read=0", "read=19")
        self.assertEqual(probe("", served, JOB)["read"], 19)

    def test_mixed_or_unbounded_receipts_fail_closed(self):
        for row in (ROW + ROW, ROW.strip(), "x" + ROW, ROW.replace("pid=3", "pid=03"),
                    ROW.replace("pid=3", "pid=4"), ROW.replace("read=0", "read=0 file=x"),
                    ROW.replace("mapped=16393", "mapped=16394"), ROW.replace("used=1", "used=3"),
                    ROW.replace("repeat_io=4099", "repeat_io=4098"),
                    ROW.replace("first_io=4099", "first_io=8196"), ROW.replace("first=1", "first=0"),
                    ROW.replace("partial=1", "partial=4"), ROW.replace("opened=2", "opened=33"),
                    ROW.replace("opens=2", "opens=1"), ROW.replace("read=0", f"read={1<<64}")):
            with self.assertRaises(ValueError):
                resources.parse("", row, JOB)
        for start, job in (("foreign", JOB), (ROW, JOB), ("", {"pid": 3})):
            with self.assertRaises(ValueError):
                resources.parse(start, ROW, job)
