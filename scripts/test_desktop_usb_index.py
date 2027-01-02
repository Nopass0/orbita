"""Offline guardrails for the ordinary fixed-geometry USB library comparison."""
from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import tomllib
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import desktop_usb
import desktop_usb_index as check
import desktop_usb_pairs as cases
import frame_timing as ft
from test_make_live_usb import sample_efi
from test_qemu_desktop_usb import API, BOOT, OPEN


CLIENT = API["CLIENT"]
BUILD = API["BUILD"]
FULL, INDEX = cases.INDEX_POLICIES


def pin(data):
    return len(data), sha256(data).hexdigest()


class Boot(unittest.TestCase):
    def test_fixed_flags_sample_and_one_system_mode_per_side(self):
        self.assertEqual(cases.fields(INDEX),
                         (INDEX, FULL, cases.FAST, "desktop-usb-index", "--fast-index-pair", "-", "1"))
        self.assertIn(FULL, API["POLICIES"])
        self.assertNotIn(INDEX, API["MEASURED"])
        with self.assertRaises(ValueError):
            cases.fields(FULL)
        switch = {"--fast-index-pair"}
        for name in (*API["POLICIES"], None):
            for full in (True, False):
                allowed = name == (FULL if full else INDEX)
                self.assertIs(cases.valid_sample(name, switch, profile=False, full=full, run=True), allowed)
                if allowed:
                    self.assertFalse(cases.valid_sample(name, set(), profile=False, full=full, run=True))
                    self.assertFalse(cases.valid_sample(name, switch, profile=True, full=full, run=True))

    def test_program_and_archive_come_first_only_in_this_experiment(self):
        first = check.inputs(CLIENT)
        files = [(1, first[0]), (2, CLIENT["DIRECTORY"]), (3, first[1])]
        ordered = desktop_usb.copy_order
        self.assertEqual([a for a, _ in ordered(0, files)], [0, 1, 2, 3])
        self.assertEqual([a for a, _ in ordered(0, iter(files), first)], [1, 3, 0, 2])
        for extra, prefix in [([], ["missing"]), ([], first * 2), (files[:1], first)]:
            with self.assertRaises(ValueError):
                ordered(0, files + extra, prefix)

    def test_no_fragment_alias_or_extra_cluster_tolerated(self):
        key = CLIENT["MAIN"]
        for line in [b"::/programs/Telegram <10-26> <30-39>\n",
                     b"::/programs/telegram <10-26>\n", b"::/programs/Telegram <1-26>\nextra\n"]:
            with patch.object(subprocess, "check_output", return_value=line), self.assertRaises(ValueError):
                check.chain("image", key)

    def test_single_cluster_does_not_allow_extra_fragments_or_wrong_sizes(self):
        key = "/programs/Discord.files/resources/build_info.json"
        line = ("::" + key).encode("ascii")
        with patch.object(subprocess, "check_output", return_value=line + b" <32>\n"):
            self.assertEqual(check.chain("image", key), [32, 32])
        for bad in (b"<0>", b"<032>", b"<32->", b"<32> <33>", b"<32>\nextra"):
            with patch.object(subprocess, "check_output", return_value=line + b" " + bad + b"\n"):
                with self.assertRaises(ValueError):
                    check.chain("image", key)

    @unittest.skipUnless(all(shutil.which(c) for c in ("mkfs.fat", "mcopy", "mmd", "mshowfat")),
                         "FAT utilities required")
    def test_actual_small_asset_before_or_after_loader_on_an_unconfirmed_boot(self):
        import desktop_usb_reads as reads
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            loader, small = root/"sample.efi", root/"data"
            loader.write_bytes(sample_efi()+b"usb: protected BOT capacity="+bytes(8192))
            small.write_bytes(bytes(171))
            key = "/programs/Discord.files/resources/build_info.json"
            pins = {BUILD["LOADER"]: pin(loader.read_bytes()), key: pin(small.read_bytes())}
            image, log = root/"packages.img", root/"usb-reads.trace"
            for first in ((), (key,)):
                desktop_usb.create(image, loader, [(small, key)], first=first)
                if first:
                    pins = dict(reversed(list(pins.items())))
                files = {name: (name, entry[0]) for name, entry in pins.items()}
                layout = check.allocation_for(image, files)
                begin, end = layout[key]
                self.assertEqual(begin, end)
                with self.assertRaises(ValueError):
                    check.checked_files(layout, files | {key: (key, 4097)})
                lba = layout["first_data_lba"] + (begin-2)*layout["sectors_per_cluster"]
                log.write_bytes(b"")
                trace = reads.Trace(root)
                log.write_bytes(f"scsi_disk_dma_command_READ Read (sector {lba}, count 1)\n".encode("ascii"))
                trace.finish()
                summary = trace.result(pins, desktop_usb.SECTORS, 512, widths=True)
                self.assertFalse(summary["window_observed"])
                self.assertTrue(summary["matches_device_bytes"])
                self.assertEqual(summary["files"][list(pins).index(key)]["requested"], 1)
                image.unlink()

    def test_verify_all_pins_and_count_the_same_cpu_and_io_on_both_sides(self):
        trial = API["boot_trial"]
        for name, index in [(FULL, None), (INDEX, 3)]:
            args = SimpleNamespace(efi=1, system=2, index=index, program=4, fast_index_pair=True,
                                   sample="first-" + name, run_button=True)
            files = {BUILD["LOADER"]: dict(sha256="a"*64)}
            for key, source in (("LIBRARIES", "SYSTEM"), ("MAIN", "PROGRAM"), ("DIRECTORY", "INDEX")):
                if key != "DIRECTORY" or index:
                    files[CLIENT[key]] = dict(zip(("bytes", "sha256"), CLIENT[source], strict=True))
            build = Mock(return_value={"files": files})
            with patch.dict(BUILD, build=build), patch.dict(trial.__globals__, exercise=Mock()) as env:
                exercise = trial(args)
                args.pkg(0)
                build.assert_called_once_with(0, 1, 2, index, [4], first=check.inputs(CLIENT))
                exercise(5, 6, 7, 8)
                env["exercise"].assert_called_once_with(
                    5, 6, 7, 8, sample=("first-" + name, "a"*64), full_system=index is None,
                    run_button=True, usb_pair=True, check_cpus=1)
                for changed in ({CLIENT["LIBRARIES"]: {}}, {CLIENT["DIRECTORY"]: {}}, {"extra": {}}):
                    with patch.dict(files, changed), self.assertRaises(ValueError):
                        trial(args)
                        args.pkg(0)

    @unittest.skipUnless(all(shutil.which(c) for c in ("mkfs.fat", "mcopy", "mdir", "mmd", "mshowfat")),
                         "FAT utilities required")
    def test_actual_fat_chains_ignore_different_efi_lengths_and_the_extra_index(self):
        build = BUILD["build"]
        with TemporaryDirectory() as temp, patch.dict(build.__globals__, PROFILE=Path(temp)):
            root = Path(temp)
            client = dict(CLIENT)
            for filename, key, size, lock in (("desktop.tar", "SYSTEM", 8193, "source-desktop"),
                                              ("desktop.idx", "INDEX", 4500, "source-desktop-index"),
                                              ("Telegram", "PROGRAM", 15199, "")):
                data = bytes(range(256)) * (size // 256) + bytes(size % 256)
                (root / filename).write_bytes(data)
                client[key] = pin(data)
                if lock:
                    (root / (lock + ".lock")).write_text("%d %s\n" % client[key])
            shapes = []
            shared = []
            for count, index in [(0, None), (12345, root / "desktop.idx"), (789, root / "desktop.idx")]:
                efi = root / "loader.efi"
                efi.write_bytes(sample_efi() + b"usb: protected BOT capacity=" + bytes(count))
                image = root / f"{count}.img"
                result = build(image, efi, root / "desktop.tar", index, [root / "Telegram"],
                               first=check.inputs(client, shared_index=index is not None))
                check.check_files(client, result["files"], BUILD["LOADER"], index is not None)
                shapes.append(check.allocation(image, client))
                if index:
                    shared.append(check.allocation(image, client, shared_index=True))
                image.unlink()
            self.assertEqual(shared[0], shared[1])
            self.assertEqual(shared[0]["program"][1] + 1, shared[0]["index"][0])
            self.assertEqual(shapes[0], shapes[1])
            self.assertEqual(shapes[0]["archive"][1] + 1, shapes[0]["program"][0])


class Summary(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.compare = API["compare"]
        self.args = self.root, INDEX, self.root / FULL, self.root / INDEX
        self.options = dict(run_button=True, full_system=None)
        overlay = patch.dict(self.compare.__globals__, review_frames=Mock())
        overlay.start()
        self.addCleanup(overlay.stop)
        end = 7 + (CLIENT["SYSTEM"][0] - 1) // 4096
        self.layout = dict(first_data_lba=3872, sectors_per_cluster=8, archive=[7, end],
                           program=[end + 1, end + 1 + (CLIENT["PROGRAM"][0] - 1) // 4096])
        for name in FULL, INDEX:
            (self.root / name).write_bytes(name.encode())
            for rank in API["RANKS"]:
                folder = self.root / f"{rank}-{name}"
                folder.mkdir()
                full = name == FULL
                reads = (64 if full else 42) << 20
                r = API["result"](BOOT, BOOT + OPEN, .3, reads, run_button=True, full_system=full)
                first = ft.Sample(60, 70 if full else 90)
                prior, login = ft.Sample(40, 50), ft.Sample(570, 590)
                r.update(sample=folder.name, efi_sha256=sha256(name.encode()).hexdigest(),
                         system_files=check.metadata(CLIENT, not full), topology=cases.topology(1),
                         common_fat=self.layout, device_read_operations_after_selection=1000 if full else 1200,
                         host_observed_ns=API["observed"](1, 20, first.finish, 120, 150, 500, 590, released=11))
                ft.add(r, dict(press_to_welcome=ft.bounds(1, prior, first),
                               run_release_to_welcome=ft.bounds(11, prior, first),
                               press_to_stable_welcome=ft.bounds(1, first, ft.Sample(100, 120)),
                               button_press_to_login=ft.bounds(150, None, login),
                               button_release_to_login=ft.bounds(500, None, login)))
                (folder / "results.json").write_text(json.dumps(r))

    def test_fast_archive_pair_only_groups_reads_of_the_full_system_transfer(self):
        trial, flag = cases.FAST_ARCHIVE_PAIR, "--fast-archive-pair"
        self.check_full_pair(trial, flag, "desktop-usb-pair")
        for policy in ("base", "usb-pair"):
            self.assertFalse(cases.valid_sample(policy, {flag}, run=True, full=True, profile=False))
        for other in ("--usb-pair", "--fast-port-pair", "--fast-worker-pair", "--fast-index-pair"):
            self.assertFalse(cases.valid_sample(trial, {other}, run=True, full=True, profile=False))
            self.assertFalse(cases.valid_sample(FULL, {flag, other}, run=True, full=True, profile=False))

    def test_fast_archive_quad_compares_with_standard_reads_and_rejects_the_pair_policy(self):
        trial, flag = cases.FAST_ARCHIVE_QUAD, "--fast-archive-quad"
        self.check_full_pair(trial, flag, "desktop-usb-quad")
        for name in ("base", "usb-pair", cases.FAST_ARCHIVE_PAIR):
            self.assertFalse(cases.valid_sample(name, {flag}, run=True, full=True, profile=False))
        self.assertFalse(cases.valid_sample(trial, {"--fast-archive-pair"},
                                            run=True, full=True, profile=False))

    def test_sequential_data_pairs_are_opt_in_and_keep_the_system_archive_unchanged(self):
        trial, flag = cases.FAST_R128_SEQ, "--fast-r128-seq"
        self.check_full_pair(trial, flag, "desktop-r128-seq")
        crates = Path(__file__).resolve().parents[1] / "crates"
        kernel = tomllib.loads((crates / "orbita-kernel/Cargo.toml").read_text())["features"]
        abi = tomllib.loads((crates / "orbita-linux-abi/Cargo.toml").read_text())["features"]
        self.assertEqual(kernel["desktop-r128-seq"], ["desktop-r128", "orbita-linux-abi/source-r128-seq"])
        self.assertEqual(abi["source-r128-seq"], ["source-r128"])
        self.assertNotIn("desktop-r128-seq", kernel[cases.FAST])
        for name in (cases.FAST_ARCHIVE_PAIR, cases.FAST_ARCHIVE_QUAD, "usb-r128"):
            self.assertFalse(cases.valid_sample(name, {flag}, run=True, full=True, profile=False))
        self.assertFalse(cases.valid_sample(trial, {"--r128-pair"}, run=True, full=True, profile=False))

    def test_observed_archive_links_are_separate_from_payload_and_default_features(self):
        trial, flag = cases.FAST_ARCHIVE_LINKS, "--fast-archive-links"
        self.check_full_pair(trial, flag, "desktop-usb-links")
        root = Path(__file__).resolve().parents[1]
        kernel = tomllib.loads((root / "crates/orbita-kernel/Cargo.toml").read_text())["features"]
        fs = tomllib.loads((root / "crates/orbita-fs/Cargo.toml").read_text())["features"]
        self.assertEqual(kernel["desktop-usb-links"], ["desktop-usb-files", "orbita-fs/protected-archive-links"])
        self.assertEqual(fs["protected-archive-links"], [])
        self.assertNotIn("desktop-usb-links", kernel[cases.FAST])
        for name in (cases.FAST_ARCHIVE_PAIR, cases.FAST_ARCHIVE_QUAD, cases.FAST_FORK_SCALAR):
            self.assertFalse(cases.valid_sample(name, {flag}, run=True, full=True, profile=False))

    def test_scalar_and_batched_fork_keep_the_same_private_fork_and_archive(self):
        trial, flag = cases.FAST_FORK_SCALAR, "--fast-fork-scalar"
        self.check_full_pair(trial, flag, "desktop-fork-scalar")
        root = Path(__file__).resolve().parents[1]
        kernel = tomllib.loads((root / "crates/orbita-kernel/Cargo.toml").read_text())["features"]
        self.assertIn(cases.COW, kernel[cases.FAST])
        self.assertNotIn("desktop-fork-scalar", kernel[cases.FAST])
        self.assertEqual(kernel["desktop-fork-scalar"], [cases.COW])
        for name in ("cow", "gdtr-cow", "base", cases.FAST_WORKER):
            self.assertFalse(cases.valid_sample(name, {flag}, run=True, full=True, profile=False))

    def test_fast_port_requires_one_consistent_switch_and_two_matching_full_images(self):
        self.check_full_pair(cases.FAST_PORT, "--fast-port-pair", "desktop-usb-port")

    def test_fast_worker_is_the_only_changed_feature_and_rejects_other_pair_flags(self):
        self.check_full_pair(cases.FAST_WORKER, "--fast-worker-pair", "desktop-worker-budget")
        for name in (cases.FAST_PORT, cases.FAST_WORKER, FULL):
            self.assertFalse(cases.valid_sample(name, {"--fast-port-pair", "--fast-worker-pair"},
                                                run=True, full=True, profile=False))
        self.assertFalse(cases.valid_sample(cases.FAST_WORKER, {"--fast-port-pair"},
                                            run=True, full=True, profile=False))

    def test_worker_series_requires_its_own_full_archive_comparison(self):
        trial, flag = cases.FAST_SERIES, "--fast-worker-series"
        self.check_full_pair(trial, flag, "desktop-worker-series")
        crates = Path(__file__).resolve().parents[1] / "crates"
        kernel = tomllib.loads((crates / "orbita-kernel/Cargo.toml").read_text())["features"]
        abi = tomllib.loads((crates / "orbita-linux-abi/Cargo.toml").read_text())["features"]
        self.assertEqual(kernel["desktop-worker-series"],
                         ["desktop-worker-budget", "orbita-linux-abi/worker-series"])
        self.assertEqual(abi["worker-series"], ["worker-budget"])
        self.assertNotIn("desktop-worker-series", kernel[cases.FAST])
        worker = "--fast-worker-pair"
        for name, flags in ((trial, {worker}), (cases.FAST_WORKER, {flag}), (FULL, {worker, flag})):
            self.assertFalse(cases.valid_sample(name, flags, run=True, full=True, profile=False))

    def test_sequential_reads_and_worker_series_on_the_same_clean_image(self):
        trial, flag = cases.FAST_SEQ_WORKER, "--fast-seq-worker"
        self.check_full_pair(trial, flag, "desktop-r128-seq,desktop-worker-series")
        for single in (cases.FAST_R128_SEQ, cases.FAST_SERIES):
            other = cases.PAIRS[single].switch
            for name, opts in ((single, {flag}), (trial, {other}), (FULL, {other, flag})):
                self.assertFalse(cases.valid_sample(name, opts, run=True, full=True, profile=False))

    def test_combined_worker_and_sequential_reads_reuse_both_kernels_on_two_cpus(self):
        trial = cases.FAST_SEQ_WORKER
        self.assertEqual(cases.fields(cases.SEQ_WORKER_AP), (*cases.fields(trial)[:-1], "2"))
        with self.assertRaises(ValueError):
            cases.fields(cases.FAST_SERIES + "-smp")
        efi = self.root / trial
        efi.write_bytes(trial.encode())
        for rank in API["RANKS"]:
            for name in (FULL, trial):
                sample = self.root / f"{rank}-{name}-smp"
                sample.mkdir()
                data = json.loads((self.root / f"{rank}-{FULL}/results.json").read_text())
                data.update(sample=sample.name, efi_sha256=sha256((self.root / name).read_bytes()).hexdigest(),
                            topology=cases.topology(2))
                target = sample / "results.json"
                target.write_text(json.dumps(data))
        args = self.root, trial, self.root / FULL, efi
        report = self.compare(*args, run_button=True, full_system=True, cpus=2)
        self.assertEqual(report["topology"], cases.topology(2))
        self.assertEqual(report["system_index_by_policy"], {FULL: False, trial: False})
        target.write_text(json.dumps(dict(data, topology=cases.topology(1))))
        with self.assertRaises(ValueError):
            self.compare(*args, run_button=True, full_system=True, cpus=2)
        with self.assertRaises(ValueError):
            self.compare(*self.args, **self.options, cpus=2)

    def test_both_full_archive_boot_trials_require_the_additional_processor(self):
        trial = API["boot_trial"]
        for name in (FULL, cases.FAST_SEQ_WORKER):
            args = SimpleNamespace(efi=1, system=2, index=None, program=4, fast_seq_worker=True,
                                   sample="first-" + name, run_button=True, check_ap=True)
            files = {BUILD["LOADER"]: dict(sha256="a"*64)}
            for key, source in (("LIBRARIES", "SYSTEM"), ("MAIN", "PROGRAM")):
                files[CLIENT[key]] = dict(zip(("bytes", "sha256"), CLIENT[source], strict=True))
            with patch.dict(BUILD, build=Mock(return_value={"files": files})), patch.dict(
                    trial.__globals__, exercise=Mock()) as env:
                invoke = trial(args)
                args.pkg(0)
                invoke(5, 6, 7, 8)
                env["exercise"].assert_called_once_with(
                    5, 6, 7, 8, sample=("first-" + name, "a"*64), full_system=True,
                    run_button=True, usb_pair=True, check_cpus=2)

    def test_archive_series_reuses_the_release_builds_and_rejects_mixed_switches(self):
        fields = cases.fields(cases.ARCHIVE_BOTH)
        self.assertEqual(cases.fields(cases.ARCHIVE_BOTH_AP), (*fields[:-1], "2"))
        self.assertEqual(fields[1:3], (cases.RELEASE_FULL, cases.RELEASE))
        args = SimpleNamespace(release_archive_both=True)
        self.assertTrue(cases.ap_supported(API["switches"](args)))
        for name in (cases.COMBINED, cases.FAST_SEQ_WORKER):
            self.assertTrue(cases.ap_supported({cases.PAIRS[name].switch}))
        args.fast_seq_worker = True
        self.assertFalse(cases.ap_supported(API["switches"](args)))
        self.assertFalse(cases.ap_supported(set()))
        self.assertFalse(cases.ap_supported({"--release-initial-paint"}))

    def test_archive_pair_and_links_change_only_the_release_archive(self):
        trial, control = cases.ARCHIVE_BOTH, cases.RELEASE_FULL
        flag, feature = "--release-archive-both", "desktop-usb-archive-both"
        self.check_full_pair(trial, flag, feature, control=control, common=cases.RELEASE)
        for other in (FULL, cases.FAST_ARCHIVE_PAIR, cases.FAST_ARCHIVE_LINKS, cases.INITIAL_PAINT):
            self.assertFalse(cases.valid_sample(other, {flag}, run=True, full=True, profile=False))
        for other in ("--fast-archive-pair", "--fast-archive-links", "--release-initial-paint"):
            self.assertFalse(cases.valid_sample(trial, {other}, run=True, full=True, profile=False))
        manifest = Path(__file__).resolve().parents[1] / "crates/orbita-kernel/Cargo.toml"
        kernel = tomllib.loads(manifest.read_text())["features"]
        self.assertEqual(kernel[feature], ["desktop-usb-pair", "desktop-usb-links"])
        self.assertNotIn(feature, kernel[cases.RELEASE])
        self.assertNotIn(feature, kernel["desktop-usb-tcp256"])
        self.assertNotIn(feature, kernel["desktop-usb-tcp128"])
        self.assertNotIn(feature, kernel[cases.FAST])

    def test_pair_port_changes_only_the_endpoint_policy_of_the_release_kernel(self):
        trial, flag, feature = cases.PAIR_PORT, "--release-pair-port", "desktop-usb-pair-port"
        self.check_full_pair(trial, flag, feature, control=cases.RELEASE_FULL, common=cases.BEFORE_PORT)
        self.assertEqual(cases.fields(cases.PAIR_PORT_AP), (*cases.fields(trial)[:-1], "2"))
        self.assertTrue(cases.ap_supported({flag}))
        self.assertFalse(cases.ap_supported({flag, "--fast-port-pair"}))
        self.assertEqual(API["switches"](SimpleNamespace(release_pair_port=True)), {flag})
        for other in (cases.FAST_PORT, cases.RX128_NEAR, cases.ARCHIVE_BOTH, "usb-r128"):
            self.assertFalse(cases.valid_sample(other, {flag}, run=True, full=True, profile=False))
        manifest = Path(__file__).resolve().parents[1] / "crates/orbita-kernel/Cargo.toml"
        kernel = tomllib.loads(manifest.read_text())["features"]
        self.assertEqual(kernel[feature], ["desktop-r128", "desktop-usb-port"])
        self.assertIn("desktop-usb-scan", kernel[cases.RELEASE])
        self.assertIn("desktop-usb-tcp256", kernel["desktop-usb-scan"])
        self.assertIn("desktop-usb-tcp128", kernel["desktop-usb-tcp256"])
        self.assertEqual(cases.BEFORE_PORT.split(",") + [feature], kernel["desktop-usb-tcp128"])
        self.assertNotIn(feature, kernel[cases.FAST])

    def test_worker_stack_trial_keeps_the_initial_stack_and_the_same_release(self):
        trial, flag, feature = cases.THREAD_STACKS, "--release-thread-stacks", "desktop-thread-stacks"
        self.check_full_pair(trial, flag, feature, control=cases.RELEASE_FULL, common=cases.RELEASE)
        self.assertEqual(cases.fields(cases.THREAD_STACKS_AP), (*cases.fields(trial)[:-1], "2"))
        self.assertTrue(cases.ap_supported({flag}))
        self.assertEqual(API["switches"](SimpleNamespace(release_thread_stacks=True)), {flag})
        for other in (cases.PAIR_PORT, cases.FAST_SEQ_WORKER, cases.FAST_SERIES):
            self.assertFalse(cases.valid_sample(other, {flag}, run=True, full=True, profile=False))
            self.assertFalse(cases.ap_supported({flag, cases.PAIRS[other].switch}))
        crates = Path(__file__).resolve().parents[1] / "crates"
        kernel = tomllib.loads((crates / "orbita-kernel/Cargo.toml").read_text())["features"]
        abi = tomllib.loads((crates / "orbita-linux-abi/Cargo.toml").read_text())["features"]
        self.assertNotIn(feature, kernel[cases.RELEASE])
        self.assertNotIn(feature, kernel["desktop-usb-tcp256"])
        self.assertNotIn(feature, kernel["desktop-usb-tcp128"])
        self.assertNotIn(feature, kernel[cases.FAST])
        self.assertEqual(kernel[feature], ["desktop-usb-files", "stack-pages", "orbita-linux-abi/worker-pages"])
        self.assertEqual(kernel["stack-pages"], [
            "command-pages", "orbita-linux-abi/stack-pages", "orbita-arch-x86_64/stack-stop"])
        self.assertEqual(abi["worker-pages"], ["stack-pages"])
        self.assertEqual(abi["stack-pages"], ["command-pages"])
        self.assertEqual(abi["thread-stacks"], ["demand-stack", "worker-pages"])

    def test_neighbors_only_extend_rx_on_the_trial_release_kernel(self):
        trial, flag, feature = cases.RX128_NEAR, "--release-rx128-near", "desktop-rx128-near"
        self.check_full_pair(trial, flag, feature, control=cases.RELEASE_FULL, common=cases.RELEASE)
        self.assertFalse(cases.ap_supported({flag}))
        args = SimpleNamespace(release_rx128_near=True)
        self.assertEqual(API["switches"](args), {flag})
        for other in (cases.FAST_R128_SEQ, "usb-r128", "usb-rx32", cases.ARCHIVE_BOTH):
            self.assertFalse(cases.valid_sample(other, {flag}, run=True, full=True, profile=False))
        crates = Path(__file__).resolve().parents[1] / "crates"
        kernel = tomllib.loads((crates / "orbita-kernel/Cargo.toml").read_text())["features"]
        abi = tomllib.loads((crates / "orbita-linux-abi/Cargo.toml").read_text())["features"]
        self.assertNotIn(feature, kernel[cases.RELEASE])
        self.assertNotIn(feature, kernel["desktop-usb-tcp256"])
        self.assertNotIn(feature, kernel["desktop-usb-tcp128"])
        self.assertNotIn(feature, kernel[cases.FAST])
        self.assertEqual(kernel[feature], ["desktop-r128-seq", "orbita-linux-abi/source-rx128-near"])
        self.assertEqual(abi["source-rx128-near"], ["source-r128-seq"])

    def test_initial_paint_uses_the_current_release_on_both_sides(self):
        trial, flag, control = cases.INITIAL_PAINT, "--release-initial-paint", cases.RELEASE_FULL
        self.check_full_pair(trial, flag, "desktop-initial-paint", control=control, common=cases.RELEASE)
        self.assertIn(control, API["POLICIES"])
        self.assertEqual(API["control_policy"](trial), control)
        for name in (FULL, cases.FAST_SEQ_WORKER, "base"):
            self.assertFalse(cases.valid_sample(name, {flag}, run=True, full=True, profile=False))
        for name in (trial, control):
            self.assertFalse(cases.valid_sample(name, {"--fast-seq-worker"}, run=True, full=True, profile=False))
        crates = Path(__file__).resolve().parents[1] / "crates"
        kernel = tomllib.loads((crates / "orbita-kernel/Cargo.toml").read_text())["features"]
        self.assertEqual(kernel[cases.RELEASE], [
            "desktop-usb-scan", "desktop-tcp-slices", "desktop-usb-hold"])
        self.assertEqual(kernel["desktop-usb-scan"], ["desktop-usb-tcp256", "desktop-tcp-cache"])
        self.assertEqual(kernel["desktop-usb-tcp256"], ["desktop-usb-tcp128", "desktop-tcp-quad"])
        self.assertEqual(kernel["desktop-usb-tcp128"], [
            cases.FAST, "desktop-r128-seq", "desktop-worker-series", "desktop-tcp-pair",
            "desktop-usb-pair-port"])
        self.assertEqual(kernel["desktop-initial-paint"],
                         ["desktop-source-window", "orbita-linux-abi/initial-paint"])
        self.assertNotIn("desktop-initial-paint", kernel[cases.FAST])

    def check_full_pair(self, trial, flag, feature, *, control=FULL, common=cases.FAST):
        self.assertEqual(cases.fields(trial),
                         (trial, control, common, feature, flag, "-", "1"))
        for policy in [trial, control]:
            self.assertTrue(cases.valid_sample(policy, {flag}, run=True, full=True, profile=False))
            for options, run, full, profile in [
                (set(), True, True, False), ({flag, "--usb-pair"}, True, True, False),
                ({flag}, False, True, False), ({flag}, True, False, False), ({flag}, True, True, True),
            ]:
                self.assertFalse(cases.valid_sample(policy, options, run=run, full=full, profile=profile))
        self.assertFalse(cases.valid_sample(INDEX, {flag}, run=True, full=True, profile=False))
        self.assertFalse(cases.valid_sample(trial, {"--fast-index-pair"}, run=True, full=True, profile=False))

        efi = self.root / trial
        efi.write_bytes(trial.encode())
        baseline = self.root / control
        if control != FULL:
            baseline.write_bytes(control.encode())
        for rank in API["RANKS"]:
            target = self.root / f"{rank}-{trial}"
            target.mkdir()
            data = json.loads((self.root / f"{rank}-{FULL}/results.json").read_text())
            if control != FULL:
                folder = self.root / f"{rank}-{control}"
                folder.mkdir()
                data.update(sample=folder.name, efi_sha256=sha256(baseline.read_bytes()).hexdigest())
                (folder / "results.json").write_text(json.dumps(data))
            data.update(sample=target.name, efi_sha256=sha256(efi.read_bytes()).hexdigest(),
                        device_read_operations_after_selection=999)
            sample = target / "results.json"
            sample.write_text(json.dumps(data))
        args = self.root, trial, baseline, efi
        options = dict(run_button=True, full_system=True)
        report = self.compare(*args, **options)
        self.assertEqual(report["system_index_by_policy"], {control: False, trial: False})
        self.assertEqual(report["device_pair"]["paired_median"], dict(bytes=0, operations=-1))
        data["common_fat"]["program"][0] += 1
        sample.write_text(json.dumps(data))
        with self.assertRaises(ValueError):
            self.compare(*args, **options)

    def test_keeps_slowdowns_and_reduced_device_traffic_separate(self):
        report = self.compare(*self.args, **self.options)
        self.assertEqual(report["control"], FULL)
        self.assertEqual(report["system_index_by_policy"], {FULL: False, INDEX: True})
        self.assertNotIn("system_index", report)
        self.assertEqual(report["common_fat"], self.layout)
        self.assertEqual(report["paired_median_ns"]["press_to_welcome"], 20)
        self.assertEqual(report["device_pair"]["paired_median"], dict(bytes=-(22 << 20), operations=200))
        self.assertEqual(len(report[ft.KEY]["samples"]), 6)
        for kwargs in [dict(full_system=False), dict(full_system=True), dict(cpus=2), dict(run_button=False)]:
            with self.assertRaises(ValueError):
                self.compare(*self.args, **{**self.options, **kwargs})

    def test_rejects_wrong_geometry_pins_timings_and_counter_origins(self):
        shifted = dict(self.layout, first_data_lba=self.layout["first_data_lba"] + 2)
        for name in FULL, INDEX:
            path = self.root / ("third-" + name) / "results.json"
            data = json.loads(path.read_text())
            bad = [dict(common_fat=shifted), dict(common_fat=dict(self.layout, sectors_per_cluster=4)),
                   dict(common_fat=dict(self.layout, archive=[7, 9])), dict(common_fat=None),
                   dict(system_index=name == FULL), dict(system_files=check.metadata(CLIENT, name == FULL)),
                   dict(guest_start={}), dict(topology=cases.topology(2)), dict(device_writes=True),
                   dict(device_read_operations_after_selection=0),
                   dict(device_reads_after_selection_bytes=check.read_floor(CLIENT, name == INDEX) - 512)]
            for change in bad:
                with self.subTest(name=name, change=change), self.assertRaises(ValueError):
                    path.write_text(json.dumps({**data, **change}))
                    self.compare(*self.args, **self.options)
            with self.assertRaises(ValueError):
                path.write_text(json.dumps({k: v for k, v in data.items() if k != ft.KEY}))
                self.compare(*self.args, **self.options)
            path.write_text(json.dumps(data))
