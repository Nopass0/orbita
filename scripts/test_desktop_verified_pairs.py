"""Synthetic host measurements for fail-closed offline comparisons."""
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import desktop_usb_reads as scsi
import desktop_verified_reads as verified
from test_desktop_verified_reads import arguments, ROW, TRIAL, WINDOW


LOADERS = {arm: [5, sha256(arm.encode("ascii")).hexdigest()] for arm in ("control", "wide", "sha")}


def fixture(app, arm, timeout=False):
    def seen(n):
        return dict(first_ns=n, confirmed_ns=n+1)

    media = {k: [n, pin or "0"*64] for k, (n, pin) in verified.common(app).items()}
    media[verified.reuse.LOADER] = LOADERS[arm]
    files, lba = [], 4096
    for name, (size, _) in media.items():
        width = (size+4095)//4096*8
        owner = name in (verified.reuse.OWNER, verified.DISCORD)
        wide = int(arm == "wide" and owner)
        files.append(dict(lba=lba, sectors=width, commands=2-wide if owner else 0,
                          requested=256 if owner else 0, commands_128k=wide, unique_sectors=256 if owner else 0,
                          coverage_sha256="b"*64))
        lba += width
    job = dict(pid=2, mapping_ms=1, startup=[{}])
    if not timeout:
        job["mount_ms"] = 23
    report = dict(app=app, verified_reads=arm, job=job, media=media, retain_resources=True, network=False,
                  jitless_requested=True, disk_writes=0, entry_only=False, device_bytes=131072, operations=2,
                  hold_ns=1, window_log_ns=None if timeout else 3, screenshots_ns=[2, 45_000_000_300]
                  if timeout else list(range(2, 41)), vendor_sha256=verified.release.PROGRAMS[app][0],
                  guest_start=None if timeout else TRIAL["verified_start"]("", WINDOW + ROW, job),
                  usb_reads=dict(matches_device_bytes=True, all_requested_bytes=131072, files=files,
                                 window_observed=not timeout, other=dict(commands=0, requested=0)),
                  resource_counts={k: 2 if k == "pid" else 0 for k in verified.resources.KEYS})
    if app == verified.CLIENT.PROFILE:
        return dict(**report, result="no_window" if timeout else "window_candidate",
                    private_library=True, addon_on_medium=True)
    first = dict(dismissed=True, presses=[dict(action="statistics-off", down_ns=6, up_ns=7)],
                 seen=[dict(**seen(4), statistics=True), dict(**seen(8), statistics=False), seen(11)])
    page = dict(presses=[dict(action=x, start_ns=n) for x, n in zip(verified.button.ButtonPage.actions,
                                                                (16, 20, 24, 33), strict=True)],
                seen=[seen(14), seen(17), seen(21), seen(30), seen(36)],
                url_sha256=sha256(verified.button.URL.encode("ascii")).hexdigest(),
                delivery_confirmed=True, characters=124, enter_ns=28, click_ns=33, release_ns=35,
                page=dict(upper_ns=30), response=dict(upper_ns=36), release_upper_ns=1)
    replay = dict(hold_ms=8, gap_ms=12, confirmed=True, expected_strokes=126, issued_strokes=126,
                  delivered_at_checkpoint=126, last_checkpoint=126, undelivered_at_checkpoint=0,
                  unconfirmed_tail=0, extra_at_checkpoint=0, first_page_upper_ns=2,
                  first_key_ns=24, injection_end_ns=27)
    return dict(**report, first_run=first, page=page, keyboard_replay=replay, result="offline_page_rendered",
                keyboard_progress=[dict(delivered=126)], private_widget=dict(payload_verified=True),
                private_executable=True, interaction_confirmed=True, navigation_confirmed=True,
                javascript_confirmed=True)


def six(app="yandex", mode="compare", timeout=False):
    return [fixture(app, arm, timeout) for arm in verified.order(mode)]


class Comparisons(unittest.TestCase):
    def test_only_one_complete_paired_profile_and_own_efi(self):
        required = TRIAL["page_requirements"]
        for mode in verified.PAIRS:
            config = dict(jitless=True, verified_control_efi=True, origin_watch=False, origin_addon=True)
            self.assertIsNone(required(arguments("discord-client", mode, **config)))
            for change in (dict(verified_control_efi=False), dict(origin_addon=False), dict(origin_watch=True)):
                self.assertIn("--verified-reads", required(arguments("discord-client", mode, **(config | change))))
            browser = dict(config, first_run=True, fast_typing=True, interactive_page=True, widget_map=True,
                           widget_file=True, widget=True, offline_page=True)
            self.assertIsNone(required(arguments("yandex", mode, **browser)))
            browser["fast_typing"] = False
            self.assertIn("--verified-reads", required(arguments("yandex", mode, **browser)))

    def test_actions_are_distinct_from_injection_and_time_differences_keep_sign(self):
        runs = six()
        for i, run in enumerate(runs):
            run["job"]["mount_ms"] = [4, 1, 5, 2, 3, 3][i]
        report = verified.summarize(runs, "yandex", "compare", LOADERS)
        self.assertTrue(report["all_candidates_wide"])
        self.assertEqual([x["mount_ms"] for x in report["candidate_minus_control"]], [-3, 3, 0])
        self.assertEqual([x["owner_commands"] for x in report["candidate_minus_control"]], [-1]*3)
        row = report["medians"]["wide"]
        self.assertEqual((row["shortcut_upper_ns"], row["enter_upper_ns"],
                          row["javascript_after_release_upper_ns"]), (1, 2, 1))
        self.assertEqual(row["owner_unique_bytes"], 131072)

    def test_wider_commands_and_repeats_can_cover_the_same_sectors(self):
        def row(at, count):
            return f"scsi_disk_dma_command_READ Read (sector {at}, count {count})\n".encode("ascii")

        def traced(data, total):
            layout = dict(first_data_lba=4000, sectors_per_cluster=8, owner=[10, 48])
            result = scsi.summarize(data, None, layout, ("owner",), verified.usb.SECTORS, total*512, widths=True)
            return result["files"][0]

        narrow = traced(row(4064, 128)*2 + row(4192, 128), 384)
        wide = traced(row(4064, 256), 256)
        shifted = traced(row(4072, 256), 256)
        self.assertEqual(narrow["unique_sectors"], 256)
        self.assertEqual(narrow["requested"], 384)
        self.assertEqual(wide["coverage_sha256"], narrow["coverage_sha256"])
        self.assertNotEqual(wide["coverage_sha256"], shifted["coverage_sha256"])

    def test_reject_mismatched_efi_asset_positions_timing_or_dropped_keys(self):
        def check(corrupt):
            runs = six()
            corrupt(runs[3])
            with self.assertRaises(ValueError):
                verified.summarize(runs, "yandex", "compare", LOADERS)

        asset = next(k for k in verified.common("yandex") if ".files/" in k)
        check(lambda r: r["media"].update({asset: [r["media"][asset][0], "c"*64]}))
        check(lambda r: r["media"].update({verified.reuse.LOADER: LOADERS["wide"]}))
        check(lambda r: r["usb_reads"]["files"][2].update(lba=8192))
        check(lambda r: r["usb_reads"].update(matches_device_bytes=False))
        check(lambda r: r["page"].update(enter_ns=33))
        check(lambda r: r["keyboard_replay"].update(undelivered_at_checkpoint=1))
        check(lambda r: r["guest_start"].update(active_us=0))
        check(lambda r: r.update(network=True))

    def test_timeout_has_no_startup_time_and_mixed_endpoints_have_no_deltas(self):
        app = verified.CLIENT.PROFILE
        runs = six(app, "compare-sha", True)
        result = verified.summarize(runs, app, "compare-sha", LOADERS)
        self.assertEqual(result["windows"], [False]*6)
        self.assertNotIn("active_us", result["medians"]["sha"])
        runs[1] = fixture(app, "sha")
        result = verified.summarize(runs, app, "compare-sha", LOADERS)
        self.assertNotIn("candidate_minus_control", result)
        self.assertNotIn("medians", result)
        runs[0]["screenshots_ns"][-1] = 20
        with self.assertRaises(ValueError):
            verified.summarize(runs, app, "compare-sha", LOADERS)

    def test_unconfirmed_trials_save_first_candidate_and_raise_after_six(self):
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            app = verified.CLIENT.PROFILE
            args = SimpleNamespace(app=app, verified_reads="compare", out=root / "proof",
                                   verified_control_efi=root / "control", efi=root / "wide")
            for path in (args.verified_control_efi, args.efi):
                path.write_bytes(path.name.encode())
            visits = []

            def boot(trial, program, *, compare_reads):
                self.assertTrue(compare_reads)
                self.assertEqual(trial.efi.name, trial.verified_reads)
                visits.append(trial.verified_reads)
                report = fixture(app, trial.verified_reads, True)
                data = trial.efi.read_bytes()
                report["media"][verified.reuse.LOADER] = [len(data), sha256(data).hexdigest()]
                trial.out.mkdir()
                (trial.out / "results.json").write_text(json.dumps(dict(report, trial=len(visits))))
                raise verified.NoWindow()

            with patch("builtins.print"), self.assertRaises(verified.NoWindow):
                verified.compare(args, None, boot)
            self.assertEqual(tuple(visits), verified.order("compare"))
            self.assertEqual(json.loads((args.out / "results.json").read_text())["trial"], 2)
            summary = json.loads((args.out / "comparison.json").read_text())
            self.assertEqual(len(summary["runs"]), 6)
            self.assertFalse(any(summary["result"]["windows"]))

    def test_widget_requires_all_common_files_before_loader_on_large_medium(self):
        build = TRIAL["BUILD"]["build"]
        files = [(None, "/system/one"), (None, "/system/two")]
        with TemporaryDirectory() as temporary, patch.dict(build.__globals__, plan=lambda *a, **kw: (files, {})):
            destination = Path(temporary) / "image"
            with patch.object(verified.usb, "create", side_effect=RuntimeError("created")) as create:
                for bad in (("/system/one",), ("/system/two", "/system/one")):
                    with self.assertRaises(ValueError):
                        build(destination, None, None, None, [], first=bad, widget=True)
                create.assert_not_called()
                first = tuple(name for _, name in files)
                with self.assertRaisesRegex(RuntimeError, "created"):
                    build(destination, None, None, None, [], first=first, widget=True)
                self.assertEqual(create.call_args.kwargs, dict(sectors=verified.usb.LARGE_SECTORS, first=first))
