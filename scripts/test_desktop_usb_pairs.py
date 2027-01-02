"""A normal combined pair changes three flags, keeps the medium, verifies APs."""
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import tomllib
import unittest
from unittest.mock import Mock, patch

import desktop_usb_pairs as cases
import test_qemu_desktop_usb as large

ONE = ("Orbita OS: smp started_cpus=1 package_apic_id_capacity=unknown initial_apic_id=0 htt_flag=false\n"
       "Orbita OS: smp AP bring-up started_cpus=1 firmware_aps=0\n")
TWO = ("Orbita OS: smp started_cpus=1 package_apic_id_capacity=2 initial_apic_id=0 htt_flag=true\r\n"
       "Orbita OS: smp AP bring-up started_cpus=2 firmware_aps=1\r\n"
       "Orbita OS: smp parallel self-test workers=1 completed=2 foreign_cpus=1 checksum_ok=true\r\n")


class Pairs(unittest.TestCase):
    def test_usb_release_matches_the_measured_pair_and_keeps_the_three_option_control(self):
        root = Path(__file__).resolve().parents[1]
        aliases = tomllib.loads((root / ".cargo/config.toml").read_text())["alias"]
        kernel = tomllib.loads((root / "crates/orbita-kernel/Cargo.toml").read_text())["features"]
        self.assertEqual(kernel[cases.FAST], ["desktop-usb-files", cases.OWNER, cases.COW, cases.MEDIA])
        self.assertFalse(set(kernel["desktop-usb-files"]) & set(kernel[cases.FAST]))
        profile = "desktop-usb-release"
        reference = "desktop-usb-tcp128"
        quad = "desktop-usb-tcp256"
        scan = "desktop-usb-scan"
        self.assertEqual(kernel[scan], [quad, "desktop-tcp-cache"])
        self.assertEqual(kernel[profile], [scan, "desktop-tcp-slices", "desktop-usb-hold"])
        self.assertEqual(kernel[quad], [reference, "desktop-tcp-quad"])
        self.assertEqual(kernel[reference], [cases.FAST, "desktop-r128-seq", "desktop-worker-series",
                                           "desktop-tcp-pair", "desktop-usb-pair-port"])
        # The former baseline must not pull in its new default transitively.
        def closure(features):
            seen = set()
            todo = list(features)
            while todo:
                item = todo.pop()
                if item in seen:
                    continue
                seen.add(item)
                todo.extend(kernel.get(item, ()))
            return seen

        _, _, before, extra, *_ = cases.fields(cases.PAIR_PORT)
        control = closure(before.split(","))
        self.assertNotIn(extra, control)
        self.assertNotIn("desktop-usb-port", control)
        previous = closure(kernel[reference])
        self.assertEqual(previous - control, {extra, "desktop-usb-port"})
        self.assertFalse(control - previous)
        # Frozen controls never include the release's short retention.
        self.assertTrue(closure([scan]).isdisjoint({"desktop-usb-hold", "desktop-tcp-reopen"}))
        self.assertEqual(closure(kernel[profile]) - closure(kernel[scan]), {
            scan, "desktop-tcp-reopen", "desktop-tcp-slices", "desktop-usb-hold",
            "orbita-linux-abi/source-tcp-reopen", "orbita-linux-abi/source-tcp-slices"})
        self.assertTrue(closure([profile]).isdisjoint({
            "desktop-reopen-profile", "desktop-usb-profile", "desktop-usb-work",
            "desktop-tcp-meter", "desktop-tcp-pages", "test-kit"}))
        self.assertEqual(closure(kernel[quad]) - previous, {
            reference, "desktop-tcp-quad", "orbita-hw/protected-read-quad",
            "orbita-fs/protected-file-quad", "orbita-linux-abi/source-tcp-quad"})
        self.assertEqual(closure(kernel[scan]) - closure(kernel[quad]), {
            quad, "desktop-tcp-cache", "desktop-tcp-reuse",
            "orbita-linux-abi/source-tcp-cache", "orbita-linux-abi/source-tcp-reuse"})
        self.assertNotIn("desktop-tcp-cache", closure([quad]))
        self.assertIn("desktop-tcp-cache", closure(["desktop-usb-apps"]))
        self.assertNotIn("desktop-tcp-quad", previous)
        self.assertNotIn("desktop-usb-quad", closure(kernel[profile]))
        self.assertIn("desktop-tcp-quad", closure(["desktop-usb-apps"]))
        self.assertEqual(cases.fields(cases.FAST_SEQ_WORKER)[2:4], (cases.FAST, ",".join(kernel[reference][1:3])))
        self.assertEqual(kernel["desktop-usb-apps"], [profile, "desktop-app-data", "desktop-sha-admission"])
        original = closure([profile, "desktop-app-data"])
        self.assertEqual(closure(kernel["desktop-usb-apps"]) - original,
                         {"desktop-sha-admission", "orbita-arch-x86_64/sha256-admission"})
        self.assertTrue({"desktop-usb-resource-table", "desktop-usb-resource-reuse",
                         "desktop-usb-reuse"} <= original)
        self.assertTrue(original.isdisjoint({"desktop-sha-admission", "desktop-verified-reads",
                                             "orbita-arch-x86_64/sha256-admission"}))
        self.assertEqual(aliases["desktop-usb"].split()[:4],
                         ["kernel", "--locked", "--no-default-features", "--features"])
        self.assertEqual(aliases["desktop-usb"].split()[-1].split(","),
                         ["v8-browser", "v8-inline-url", "desktop-screenshots", "package-pipeline", profile])
        self.assertIn(cases.COMBINED, cases.MEDIA_POLICIES)
        self.assertEqual(cases.fields(cases.WITH_AP)[3], cases.FAST)
        workflow = (root / ".github/workflows/desktop-release.yml").read_text()
        self.assertIn("features=" + aliases["desktop-usb"].split()[-1] + ",desktop-usb-outcome", workflow)
        source = (root / ".github/workflows/source-desktop.yml").read_text()
        common = aliases["desktop-usb"].split()[-1].rsplit(",", 1)[0]
        variants = [line.strip() for line in source.splitlines() if line.strip().startswith("features=v8-browser,")]
        self.assertTrue(variants)
        for assignment in variants:
            self.assertEqual(assignment.split("=", 1)[1].split(",")[:4], common.split(","))

    def test_literal_plans_keep_previous_comparisons_distinct(self):
        self.assertEqual(cases.fields("gdtr-cow-media"),
                         ("gdtr-cow-media", "gdtr-cow", "desktop-owner-gdtr,desktop-private-fork",
                          "desktop-media-gdtr", "-", "-", "1"))
        self.assertEqual(cases.fields(cases.COMBINED),
                         (cases.COMBINED, "base", "-",
                          "desktop-usb-fast",
                          "--base-media-pair", "-", "1"))
        self.assertEqual(cases.fields(cases.WITH_AP), (*cases.fields(cases.COMBINED)[:-1], "2"))
        self.assertEqual(large.API["control_policy"](cases.COMBINED), "base")
        self.assertEqual(large.API["control_policy"]("gdtr-cow-media"), "gdtr-cow")
        for bad in ("base", "compact-reader", "-x", "base gdtr", "usb-profile,test-kit"):
            with self.assertRaises(ValueError):
                cases.fields(bad)

    def test_each_matching_switch_is_exclusive_and_both_sides_use_it(self):
        api = large.API
        for variant, pair in cases.PAIRS.items():
            self.assertEqual(api["control_policy"](variant), pair.control)
            flags = {pair.switch} if pair.switch else set()
            for name in (variant, pair.control):
                profile = name in api["MEASURED"]
                full = name not in cases.ARCHIVE_TRIALS
                self.assertTrue(cases.valid_sample(name, flags, profile=profile, full=full, run=True))
                self.assertFalse(cases.valid_sample(name, flags, profile=not profile, full=full, run=True))
                if pair.switch:
                    for other in cases.PAIRS.values():
                        if other.switch and other.switch != pair.switch:
                            self.assertFalse(cases.valid_sample(name, flags | {other.switch},
                                                                profile=profile, full=full, run=True))
                    self.assertFalse(cases.valid_sample(name, flags, profile=profile, full=not full, run=True))
                    self.assertFalse(cases.valid_sample(name, flags, profile=profile, full=full, run=False))

    def test_physical_boot_telemetry_precedes_the_launch_and_has_no_fallback(self):
        for cpus, snapshot in [(1, ONE), (2, TWO)]:
            self.assertEqual(cases.confirm(snapshot, snapshot + large.OPEN, cpus), cases.topology(cpus))
            for bad in [snapshot[:-1], snapshot + snapshot, snapshot.replace("initial_apic_id=0", "initial_apic_id=1"),
                        snapshot.replace("firmware_aps=", "firmware_aps=0"), ONE if cpus == 2 else TWO]:
                with self.assertRaises(ValueError):
                    cases.confirm(bad, bad + large.OPEN, cpus)
            with self.assertRaises(ValueError):
                cases.confirm(snapshot, snapshot + large.OPEN + snapshot, cpus)
        for bad in ["completed=1", "foreign_cpus=0", "workers=0", "checksum_ok=false"]:
            key = bad.split("=")[0]
            before = TWO.replace(key + "=", bad + " ")
            with self.assertRaises(ValueError):
                cases.confirm(before, before, 2)
        with self.assertRaises(ValueError):
            cases.topology(True)

    def test_fat_verification_selects_direct_host_counters_for_both_cpu_counts(self):
        trial = large.API["boot_trial"]
        for cpus in [1, 2]:
            args = SimpleNamespace(efi=1, system=2, index=None, program="Telegram",
                                   sample="first-base", run_button=True, base_media_pair=True,
                                   check_ap=cpus == 2)
            build = large.API["BUILD"]
            client = large.API["CLIENT"]
            program = dict(zip(("bytes", "sha256"), client["PROGRAM"], strict=True))
            readback = {"files": {client["MAIN"]: program, build["LOADER"]: {"sha256": "a"*64}}}
            with patch.dict(build, build=Mock(return_value=readback)), patch.dict(
                    trial.__globals__, exercise=Mock()) as env:
                invoke = trial(args)
                args.pkg(0)
                invoke(1, 2, 3, 4)
                env["exercise"].assert_called_once_with(
                    1, 2, 3, 4, sample=("first-base", "a"*64), run_button=True,
                    full_system=True, usb_pair=True, check_cpus=cpus)

    def test_both_series_keep_their_own_physical_evidence_and_delays(self):
        api = large.API
        compare = api["compare"]
        with TemporaryDirectory() as directory, patch.dict(compare.__globals__, review_frames=Mock()):
            root = Path(directory)
            policies = ("base", cases.COMBINED)
            for p in policies:
                (root / p).write_bytes(p.encode())
            args = root, cases.COMBINED, root / "base", root / cases.COMBINED
            for cpus, delta in [(1, -6), (2, 7)]:
                suffix = "-smp" if cpus == 2 else ""
                for rank in api["RANKS"]:
                    for policy in policies:
                        sample = rank + "-" + policy + suffix
                        path = root / sample
                        path.mkdir()
                        data = api["result"](large.BOOT, large.BOOT + large.OPEN, .42,
                                              api["CLIENT"]["SYSTEM"][0] + 4096,
                                              run_button=True, full_system=True)
                        first = 70 if policy == "base" else 70 + delta
                        data.update(sample=sample, efi_sha256=sha256(policy.encode()).hexdigest(),
                                    topology=cases.topology(cpus), device_read_operations_after_selection=42,
                                    host_observed_ns=api["observed"](1, 20, first, 120, 150, 500, 590,
                                                                    released=11))
                        (path / "results.json").write_text(json.dumps(data))
                report = compare(*args, run_button=True, full_system=True, cpus=cpus)
                self.assertEqual(report["paired_median_ns"]["press_to_welcome"], delta)
                self.assertEqual(report["topology"]["cpus"], cpus)
                self.assertEqual(report["device_pair"]["paired_median"], {"bytes": 0, "operations": 0})
                target = path / "results.json"
                saved = target.read_text()
                for changes in (dict(topology=cases.topology(3 - cpus)), dict(topology=None),
                                dict(topology=dict(data["topology"], bsp_apic_id=False)),
                                dict(guest_work={}), dict(guest_start={}), dict(device_writes=True),
                                dict(sample="first-base"), dict(device_read_operations_after_selection=0)):
                    target.write_text(json.dumps(dict(data, **changes)))
                    with self.assertRaises(ValueError):
                        compare(*args, run_button=True, full_system=True, cpus=cpus)
                target.write_text(saved)


if __name__ == "__main__":
    unittest.main()
