"""Guard the pinned offline Phone measurements without opening a network connection."""
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import yaml
import phone_foss_ci as runner


class SignedPhone(unittest.TestCase):
    def test_same_efi_fresh_disks_and_no_software_cpu_fallback(self):
        for name, cores in (("two", 2), ("four", 4), ("providers", 3)):
            raw = Path(name)
            cmd = runner.command(name, Path("release.apk"), raw)
            self.assertEqual(cmd[cmd.index("--cpu-accelerator") + 1], "kvm")
            self.assertEqual(cmd[cmd.index("--cpus") + 1], str(cores))
            self.assertEqual(cmd[cmd.index("--out") + 1], name)
            self.assertEqual(cmd[cmd.index("--apk") + 1], "release.apk")
            self.assertNotIn("--download", cmd)
            self.assertEqual("--check-parallel-hashes" in cmd, cores == 4)
            self.assertEqual("--providers" in cmd, name == "providers")

    def test_measurements_are_bound_to_the_approved_file_and_boot(self):
        sample = dict(architecture="x86_64", file_sha256=runner.PROBE["APK"][2],
                      activity=False, dex_files=6, apk_bytes=runner.PROBE["APK"][1],
                      guest_scan={"online_workers": 3}, guest_open_ms=[12, 10])
        with TemporaryDirectory() as tmp:
            folder = Path(tmp)
            report = folder / "stream.json"
            report.write_text(json.dumps(sample))
            self.assertEqual(runner.read_case("four", folder), sample)
            with self.assertRaises(ValueError):
                runner.read_case("two", folder)
            for edits in [dict(architecture="arm64"), dict(activity=True), dict(file_sha256="0" * 64),
                          dict(guest_open_ms=[1]), dict(guest_open_ms=[False, 4]),
                          dict(guest_open_ms=[-1, 2]), dict(apk_bytes=1), dict(dex_files=5)]:
                report.write_text(json.dumps(sample | edits))
                with self.subTest(edits=edits), self.assertRaises(ValueError):
                    runner.read_case("four", folder)
            case = sample | dict(ordinary_guest_open_ms=42)
            (folder / "contract.json").write_text(json.dumps(case))
            self.assertEqual(runner.read_case("providers", folder), case)

    def test_native_probe_accepts_only_one_exact_pass_in_a_pinned_host_run(self):
        name = "storage::prologue::file::tests::host::pinned_provider_native_execution"
        passed = f"test {name} ... ok\n"
        with TemporaryDirectory() as tmp, patch.object(subprocess, "run") as run:
            apk = Path(tmp) / "fixture.apk"
            apk.touch()
            run.return_value.stdout = "running 1 test\n" + passed
            runner.check_native(apk)
            cmd = run.call_args.args[0]
            self.assertIn("--locked", cmd)
            self.assertIn("--ignored", cmd)
            self.assertIn("--exact", cmd)
            self.assertIn(name, cmd)
            self.assertEqual(run.call_args.kwargs["env"]["ORBITA_TELEGRAM_FOSS_APK"], str(apk.resolve()))
            self.assertTrue(run.call_args.kwargs["check"])
            for text in ("running 0 tests\n", passed * 2, passed.replace("ok", "ignored"),
                         passed.replace(name, name + "_other")):
                run.return_value.stdout = text
                with self.assertRaises(ValueError):
                    runner.check_native(apk)

    def test_recording_is_a_separate_fourth_boot_with_the_same_execution_boundary(self):
        trace = dict(code_bytes=1, calls=2, steps=3, attach_api=19)
        with TemporaryDirectory() as tmp, patch.object(subprocess, "run") as start, \
                patch.object(runner, "read_case", return_value=trace), patch.object(runner, "validate_capture") as check:
            work = Path(tmp)
            apk = work / "signed.apk"
            out = work / "artifacts"
            out.mkdir()
            raw = work / "replay"
            raw.mkdir()
            (raw / "navigation.mp4").write_bytes(b"recording")
            with self.assertRaises(ValueError):
                runner.video_run(apk, work, out, (1, 1, 3, 19))
            self.assertFalse(list(out.iterdir()))
            check.assert_not_called()
            runner.video_run(apk, work, out, (1, 2, 3, 19))
            expected = runner.command("four", apk, raw)
            self.assertNotIn("--record-stream", expected)
            self.assertEqual(start.call_args.args[0], expected + ["--record-stream"])
            check.assert_called_once_with(raw / "navigation.mp4")
            self.assertEqual((out / "recording/open.mp4").read_bytes(), b"recording")
            with self.assertRaises(FileExistsError):
                runner.video_run(apk, work, out, (1, 2, 3, 19))

    def test_only_complete_silent_portrait_movies_can_be_published(self):
        stream = dict(codec_type="video", codec_name="h264", height=1040, width=480,
                      avg_frame_rate="4/1", nb_read_frames="40")
        with TemporaryDirectory() as tmp, patch.object(subprocess, "run") as probe:
            movie = Path(tmp) / "test.mp4"
            movie.touch()
            with self.assertRaises(ValueError):
                runner.validate_capture(movie)
            movie.write_bytes(b"nonempty")
            probe.return_value.stdout = json.dumps(dict(streams=[stream]))
            runner.validate_capture(movie)
            self.assertIn("-count_frames", probe.call_args.args[0])
            for invalid in ([], [stream, dict(codec_type="audio")], [dict(stream, width=800)],
                            [dict(stream, codec_name="rawvideo")], [dict(stream, avg_frame_rate="30/1")],
                            [dict(stream, nb_read_frames="2401")], [dict(stream, nb_read_frames="3")],
                            [dict(stream, nb_read_frames="N/A")]):
                probe.return_value.stdout = json.dumps(dict(streams=invalid))
                with self.assertRaises(ValueError):
                    runner.validate_capture(movie)
            alias = movie.with_name("alias.mp4")
            alias.symlink_to(movie)
            with self.assertRaises(ValueError):
                runner.validate_capture(alias)

    def test_only_screen_and_measurement_outputs(self):
        flow = runner.ROOT.parent / ".github/workflows/phone-foss.yml"
        data = yaml.safe_load(flow.read_text())
        self.assertEqual(data.get("on", data.get(True)), {"workflow_dispatch": None})
        self.assertEqual(data["permissions"], {"contents": "read"})
        steps = data["jobs"]["check"]["steps"]
        for step in steps:
            if "run" in step:
                subprocess.run(["bash", "-n"], input=step["run"], text=True, check=True)
        self.assertEqual(steps[-1]["with"]["path"].split(), [
            "target/phone-foss/*/report.json", "target/phone-foss/*/*.png",
            "target/phone-foss/recording/open.mp4"])
        self.assertIn("test-android-bootstrap", steps[-3]["run"])
        self.assertIn("scripts/qemu-ci-cpu.sh", steps[-2]["run"])
        self.assertIn("scripts/phone_foss_ci.py --download --check-native --record", steps[-2]["run"])


if __name__ == "__main__":
    unittest.main()
