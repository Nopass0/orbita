"""Run the CI launchers with a fake KVM node, ACL, guests and video tools."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


# Bash loads this before each script, including the accelerator selector.
# PATH contains only bash and mkdir. No real sudo, Python guest or QEMU can run.
MOCKS = r"""
test() {
    if [[ ${2-} != /dev/kvm ]]; then builtin test "$@"; return; fi
    local state
    state=$(<state)
    case "$1" in
        -e) [[ "$state" != missing ]] ;;
        -L) [[ "$state" == symlink ]] ;;
        -c) [[ "$state" != missing && "$state" != invalid ]] ;;
        -r|-w) [[ "$state" == ready || "$state" == blocked ]] ;;
        *) return 2 ;;
    esac
}
id() { [[ "$*" == -u ]] && echo 1234; }
sudo() {
    echo "sudo $*" >> events
    echo "sudo diagnostic"
    if [[ ${ACL_FAIL:-} == yes ]]; then return 1; fi
    echo ready > state
}
python3() {
    if [[ "$1" == -c ]]; then
        echo open >> events
        [[ $(<state) == ready ]]
        return
    fi
    echo "$*" >> events
    if [[ "$2" == scripts/telegram_pair.py && "$3" == proof/cpu-2 && "${PAIR_EXIT:-0}" == late ]]; then return 2; fi
    if [[ "$2" == scripts/telegram_pair.py && "${PAIR_EXIT:-0}" == 2 ]]; then return 2; fi
    echo "${RESET:-denied}" > state
    if [[ "$*" == *--record-click* ]]; then
        while [[ "$1" != --output ]]; do shift; done
        mkdir -p "$2/telegram-desktop-test"
        for action in welcome settings dismiss close; do
            echo mock > "$2/telegram-desktop-test/$action-click.mp4"
        done
    fi
    return "${GUEST_EXIT:-0}"
}
qemu-system-x86_64() { exit 99; }
ffmpeg() { :; }
ffprobe() { :; }
"""

ACL = "sudo -n setfacl -m u:1234:rw /dev/kvm"
CANVAS = ("qemu-canvas", "pkg", "proof")
TELEGRAM = ("qemu-telegram-cold", "efi", "pkg", "code", "vars", "proof")


@unittest.skipUnless(os.name == "posix" and shutil.which("bash"), "requires Bash")
class GuestAccess(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for name in ("bash", "mkdir"):
            (self.root / name).symlink_to(shutil.which(name))
        (self.root / "scripts").symlink_to(Path(__file__).resolve().parent)
        for name in TELEGRAM[1:5]:
            (self.root / name).touch()
        (self.root / "mocks").write_text(MOCKS)

    def launch(self, script, *args, state="ready", **env):
        (self.root / "state").write_text(state)
        log = self.root / "events"
        log.write_text("")
        result = subprocess.run(
            ["bash", f"scripts/{script}.sh", *args], cwd=self.root, timeout=5,
            capture_output=True, text=True,
            env={"PATH": str(self.root), "BASH_ENV": str(self.root / "mocks"),
                 "GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "github-hosted", **env})
        self.events = log.read_text().splitlines()
        return result

    def test_canvas_renews_acl_before_shortcuts_and_office(self):
        result = self.launch(*CANVAS)
        self.assertEqual(result.returncode, 0, result.stderr)
        paint = "-B scripts/qemu-paint.py --pkg pkg --cpu-accelerator kvm"
        self.assertEqual(self.events, [
            "open", f"{paint} --out proof/layers",
            ACL, "open", f"{paint} --shortcuts --out proof/shortcuts",
            ACL, "open", "-B scripts/qemu-office.py --pkg pkg --cpu-accelerator kvm --out proof/office"])
        self.assertEqual((self.root / "proof/accelerator.txt").read_text(), "kvm\n")

    def test_telegram_checks_both_boots_with_the_same_images(self):
        result = self.launch(*TELEGRAM, state="denied", ORBITA_QEMU_ACCEL="auto")
        self.assertEqual(result.returncode, 0, result.stderr)
        command = ("-B scripts/qemu-elf.py telegram-desktop efi pkg code vars --cpus 1 "
                   "--memory 3072 --timeout 900 --telegram-native --telegram-launcher "
                   "--telegram-settings --accel kvm --output proof/")
        self.assertEqual(self.events, [
            ACL, "open", command + "measure --require-cold --telegram-quick-input",
            ACL, "open", command + "interaction --record-click"])

    def test_paired_kvm_changes_only_the_kernel_and_separates_recording(self):
        self.assert_paired_launch("")

    def test_batch_comparison_uses_the_same_abba_order_and_an_explicit_parser_mode(self):
        self.assert_paired_launch(" --batch", ORBITA_TELEGRAM_BATCH="1")

    def test_batch_turn_keeps_the_same_single_cpu_order_and_explicit_parser(self):
        self.assert_paired_launch(" --batch-turn", ORBITA_TELEGRAM_BATCH="batch-turn")

    def test_serial_comparison_uses_the_same_abba_order_and_an_explicit_parser_mode(self):
        self.assert_paired_launch(" --serial", ORBITA_TELEGRAM_SERIAL="1")

    def test_vectors_comparison_uses_the_same_abba_order_and_an_explicit_parser_mode(self):
        self.assert_paired_launch(" --vectors", ORBITA_TELEGRAM_VECTORS="1")

    def test_private_fork_pairs_only_the_verifier_and_keeps_abba_order(self):
        self.assert_paired_launch(" --private-paired", cpus=2, ORBITA_TELEGRAM_BATCH="private-paired")

    def assert_paired_launch(self, flags, cpus=1, **env):
        (self.root / "control").touch()
        result = self.launch(*TELEGRAM, ORBITA_TELEGRAM_BASELINE="control", **env)
        self.assertEqual(result.returncode, 0, result.stderr)
        command = (f"-B scripts/qemu-elf.py telegram-desktop {{}} pkg code vars --cpus {cpus} "
                   "--memory 3072 --timeout 900 --telegram-native --telegram-launcher "
                   "--telegram-settings --accel kvm --output proof/")
        self.assertEqual(self.events, [
            "open", command.format("efi") + "measure --require-cold",
            ACL, "open", command.format("control") + "baseline1 --require-cold",
            ACL, "open", command.format("control") + "baseline2 --require-cold",
            ACL, "open", command.format("efi") + "repeat --require-cold",
            "-B scripts/telegram_pair.py proof" + flags,
            ACL, "open", command.format("efi") + "interaction --record-click"])

    def test_library_demand_uses_two_isolated_abba_series_and_no_recording(self):
        self.check_demand_series("demand-libraries")

    def test_reuse_demand_runs_full_controls_and_records_all_selected_page_counters(self):
        self.check_demand_series("demand-reuse")

    def test_direct_reader_changes_only_the_two_experimental_boots_per_cpu(self):
        self.check_demand_series("demand-direct", "--telegram-demand-shared-window --telegram-demand-borrow")

    def test_combined_compares_against_the_full_reader_on_eight_cold_boots(self):
        self.check_demand_series("demand-combined", "--telegram-demand-sector --telegram-demand-block")

    def test_combined_compares_against_direct_on_eight_cold_boots(self):
        self.check_demand_series("demand-combined-direct", "--telegram-demand-sector --telegram-demand-block",
                                 control="--telegram-demand-shared-window --telegram-demand-borrow")

    def test_combined_requires_kvm_and_does_not_publish_a_failed_comparison(self):
        (self.root / "control").touch()
        for mode in ("demand-combined", "demand-combined-direct"):
            for accelerator in ("tcg", "kvm:tcg"):
                result = self.launch(*TELEGRAM, ORBITA_QEMU_ACCEL=accelerator,
                                     ORBITA_TELEGRAM_BASELINE="control", ORBITA_TELEGRAM_BATCH=mode)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(self.events, [])
        result = self.launch(*TELEGRAM, PAIR_EXIT="late", ORBITA_TELEGRAM_BASELINE="control",
                             ORBITA_TELEGRAM_BATCH="demand-combined-direct")
        self.assertEqual(result.returncode, 2)
        self.assertFalse((self.root / "proof/cpu-1/pair.txt").exists())
        self.assertTrue((self.root / "proof/cpu-2").is_dir())
        self.assertFalse((self.root / "proof/cpu-2/pair.txt").exists())

    def test_stack_compares_full_readers_on_eight_unpolled_offline_boots(self):
        self.check_demand_series("demand-stack", "", same_reader=True)

    def test_worker_stack_uses_the_full_reader_on_all_eight_cold_boots(self):
        self.check_demand_series("thread-stacks", "", same_reader=True)

    def test_page_gdtr_uses_the_full_reader_on_all_eight_cold_boots(self):
        self.check_demand_series("page-gdtr", "", same_reader=True)

    def test_new_stack_policies_never_publish_an_incomplete_cpu_series(self):
        (self.root / "control").touch()
        for mode in ("thread-stacks", "page-gdtr"):
            result = self.launch(*TELEGRAM, ORBITA_QEMU_ACCEL="tcg", ORBITA_TELEGRAM_BASELINE="control",
                                 ORBITA_TELEGRAM_BATCH=mode)
            self.assertEqual(result.returncode, 2)
            self.assertEqual(self.events, [])
            result = self.launch(*TELEGRAM, PAIR_EXIT="late", ORBITA_TELEGRAM_BASELINE="control",
                                 ORBITA_TELEGRAM_BATCH=mode)
            self.assertEqual(result.returncode, 2)
            for cpus in (1, 2):
                self.assertTrue((self.root / f"proof/cpu-{cpus}").is_dir())
                self.assertFalse((self.root / f"proof/cpu-{cpus}/pair.txt").exists())
            shutil.rmtree(self.root / "proof")

    def test_paired_buffers_only_run_the_full_reader_on_two_cpus(self):
        self.check_demand_series("paired-buffer", "", same_reader=True, cpu_counts=(2,))
        self.assertFalse((self.root / "proof/cpu-1").exists())

    def test_paired_buffers_never_publish_a_failed_comparison(self):
        (self.root / "control").touch()
        for accelerator in ("tcg", "kvm:tcg"):
            result = self.launch(*TELEGRAM, ORBITA_QEMU_ACCEL=accelerator,
                                 ORBITA_TELEGRAM_BASELINE="control", ORBITA_TELEGRAM_BATCH="paired-buffer")
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(self.events, [])
        result = self.launch(*TELEGRAM, PAIR_EXIT="2", ORBITA_TELEGRAM_BASELINE="control",
                             ORBITA_TELEGRAM_BATCH="paired-buffer")
        self.assertEqual(result.returncode, 2)
        self.assertFalse((self.root / "proof/cpu-2/pair.txt").exists())

    def test_stack_never_falls_back_to_emulation_or_a_partial_comparison(self):
        (self.root / "control").touch()
        for accel in ("tcg", "kvm:tcg"):
            result = self.launch(*TELEGRAM, ORBITA_QEMU_ACCEL=accel, ORBITA_TELEGRAM_BASELINE="control",
                                 ORBITA_TELEGRAM_BATCH="demand-stack")
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(self.events, [])
        result = self.launch(*TELEGRAM, RESET="missing", ORBITA_TELEGRAM_BASELINE="control",
                             ORBITA_TELEGRAM_BATCH="demand-stack")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(len(self.events), 2)
        self.assertTrue(self.events[-1].endswith("proof/cpu-1/measure --require-cold"))
        self.assertFalse((self.root / "proof/cpu-1/pair.txt").exists())
        self.assertFalse((self.root / "proof/cpu-2").exists())

    def test_sparse_tlb_both_kernels_use_the_direct_reader_on_all_eight_boots(self):
        self.check_demand_series("sparse-invlpg", "--telegram-demand-shared-window --telegram-demand-borrow",
                                 same_reader=True)

    def test_four_page_threshold_uses_the_same_offline_measurements(self):
        self.check_demand_series("sparse-invlpg4", "--telegram-demand-shared-window --telegram-demand-borrow",
                                 same_reader=True)

    def check_demand_series(self, mode, candidate=None, *, same_reader=False, cpu_counts=(1, 2), control=""):
        (self.root / "control").touch()
        result = self.launch(*TELEGRAM, ORBITA_TELEGRAM_BASELINE="control",
                             ORBITA_QEMU_ACCEL="auto", ORBITA_TELEGRAM_BATCH=mode)
        self.assertEqual(result.returncode, 0, result.stderr)
        expected = []
        for n in cpu_counts:
            command = (f"-B scripts/qemu-elf.py telegram-desktop {{}} pkg code vars --cpus {n} "
                       "--memory 3072 --timeout 900 --telegram-native --telegram-launcher "
                       f"--telegram-settings --accel kvm --output proof/cpu-{n}/")
            for name, kernel in (("measure", "efi"), ("baseline1", "control"),
                                 ("baseline2", "control"), ("repeat", "efi")):
                if expected:
                    expected.append(ACL)
                args = f"--telegram-{mode}" if candidate is None else candidate
                selected = args if kernel == "efi" or same_reader else control
                flags = " " + selected if selected else ""
                expected.extend(["open", command.format(kernel) + name + " --require-cold" + flags])
            expected.append(f"-B scripts/telegram_pair.py proof/cpu-{n} --{mode} --cpus {n}")
            self.assertTrue((self.root / f"proof/cpu-{n}/pair.txt").is_file())
        self.assertEqual(self.events, expected)

    def test_library_demand_stops_when_kvm_disappears_between_guests(self):
        (self.root / "control").touch()
        result = self.launch(*TELEGRAM, RESET="missing", ORBITA_TELEGRAM_BASELINE="control",
                             ORBITA_TELEGRAM_BATCH="demand-libraries")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(len(self.events), 2)
        self.assertIn("proof/cpu-1/measure --require-cold --telegram-demand-libraries", self.events[-1])
        self.assertFalse((self.root / "proof/cpu-1/pair.txt").exists())
        self.assertFalse((self.root / "proof/cpu-2").exists())

    def test_library_demand_requires_kvm_before_creating_either_series(self):
        (self.root / "control").touch()
        for accel in ("auto", "kvm", "tcg", "kvm:tcg"):
            with self.subTest(accel=accel):
                result = self.launch(*TELEGRAM, state="missing", ORBITA_TELEGRAM_BASELINE="control",
                                     ORBITA_QEMU_ACCEL=accel, ORBITA_TELEGRAM_BATCH="demand-libraries")
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(self.events, [])
                self.assertFalse((self.root / "proof").exists())

    def test_comparisons_require_a_control_and_reject_unknown_or_combined_modes_before_boot(self):
        (self.root / "control").touch()
        for batch, serial, vectors, control in (
                ("demand-combined", "0", "0", ""), ("demand-combined", "1", "0", "control"),
                ("demand-combined", "0", "1", "control"),
                ("demand-combined-direct", "0", "0", ""), ("demand-combined-direct", "1", "0", "control"),
                ("demand-combined-direct", "0", "1", "control"),
                ("paired-buffer", "0", "0", ""), ("paired-buffer", "1", "0", "control"),
                ("paired-buffer", "0", "1", "control"),
                ("demand-stack", "0", "0", ""), ("demand-stack", "1", "0", "control"),
                ("demand-stack", "0", "1", "control"),
                ("thread-stacks", "0", "0", ""), ("thread-stacks", "1", "0", "control"),
                ("page-gdtr", "0", "0", ""), ("page-gdtr", "0", "1", "control"),
                ("demand-libraries", "0", "0", ""), ("demand-libraries", "1", "0", "control"),
                ("demand-libraries", "0", "1", "control"),
                ("private-paired", "0", "0", ""), ("private-paired", "1", "0", "control"),
                ("private-paired", "0", "1", "control"),
                ("batch-turn", "0", "0", ""), ("batch-turn", "1", "0", "control"),
                ("batch-turn", "0", "1", "control"),
                ("1", "0", "0", ""), ("0", "1", "0", ""), ("0", "0", "1", ""),
                ("1", "1", "0", "control"), ("1", "0", "1", "control"), ("0", "1", "1", "control"),
                ("yes", "0", "0", "control"), ("2", "0", "0", "control"),
                ("0", "yes", "0", "control"), ("0", "2", "0", "control"),
                ("0", "0", "yes", "control"), ("0", "0", "2", "control")):
            with self.subTest(batch=batch, serial=serial, vectors=vectors, control=control):
                result = self.launch(*TELEGRAM, ORBITA_TELEGRAM_BATCH=batch,
                                     ORBITA_TELEGRAM_SERIAL=serial, ORBITA_TELEGRAM_VECTORS=vectors,
                                     ORBITA_TELEGRAM_BASELINE=control)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertEqual(self.events, [])
                self.assertFalse((self.root / "proof").exists())

    def test_paired_control_must_exist_and_be_distinct(self):
        for file in ("efi", "missing"):
            result = self.launch(*TELEGRAM, ORBITA_TELEGRAM_BASELINE=file)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(self.events, [])

    def test_tcg_only_runs_the_two_functional_proofs(self):
        self.assert_functional_only()

    def test_batch_never_compares_tcg_timings(self):
        self.assert_functional_only(ORBITA_TELEGRAM_BATCH="1")

    def test_serial_never_compares_tcg_timings(self):
        self.assert_functional_only(ORBITA_TELEGRAM_SERIAL="1")

    def test_private_fork_with_two_cpus_never_compares_tcg_timings(self):
        self.assert_functional_only(ORBITA_TELEGRAM_BATCH="private-paired")

    def test_batch_turn_never_compares_tcg_timings(self):
        self.assert_functional_only(ORBITA_TELEGRAM_BATCH="batch-turn")

    def test_vectors_never_compare_tcg_timings(self):
        self.assert_functional_only(ORBITA_TELEGRAM_VECTORS="1")

    def assert_functional_only(self, **env):
        (self.root / "control").touch()
        result = self.launch(*TELEGRAM, ORBITA_TELEGRAM_BASELINE="control",
                             ORBITA_QEMU_ACCEL="tcg", **env)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.events), 2)
        self.assertTrue(all("--accel tcg" in event for event in self.events))
        self.assertFalse((self.root / "proof/pair.txt").exists())

    def test_auto_pins_tcg_if_kvm_initially_absent(self):
        result = self.launch(*TELEGRAM, state="missing", RESET="ready", ORBITA_QEMU_ACCEL="auto")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.events), 2)
        for guest in self.events:
            self.assertIn("--accel tcg", guest)

    def test_telegram_defaults_to_requiring_hardware(self):
        result = self.launch(*TELEGRAM, state="missing")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.events, [])
        self.assertFalse((self.root / "proof").exists())

    def test_accelerator_fallback_lists_are_rejected(self):
        result = self.launch(*TELEGRAM, ORBITA_QEMU_ACCEL="kvm:tcg")
        self.assertEqual(result.returncode, 2)
        self.assertEqual(self.events, [])
        self.assertFalse((self.root / "proof").exists())

    def test_lost_device_stops_the_series(self):
        result = self.launch(*CANVAS, RESET="missing")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(len(self.events), 2)
        self.assertIn("--out proof/layers", self.events[-1])

    def test_access_failures_do_not_start_a_guest_or_select_tcg(self):
        for state, extra, events in [
                ("denied", {"GITHUB_ACTIONS": ""}, []),
                ("denied", {"RUNNER_ENVIRONMENT": "self-hosted"}, []),
                ("denied", {"ACL_FAIL": "yes"}, [ACL]),
                ("blocked", {}, ["open"]), ("invalid", {}, []), ("symlink", {}, [])]:
            with self.subTest(state=state, env=extra):
                result = self.launch("qemu-ci-cpu", state=state, **extra)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(result.stdout, "")
                self.assertEqual(self.events, events)

    def test_guest_failure_is_not_retried(self):
        result = self.launch(*TELEGRAM, GUEST_EXIT="17")
        self.assertEqual(result.returncode, 17)
        self.assertEqual(len(self.events), 2)
        self.assertIn("--require-cold", self.events[-1])


if __name__ == "__main__":
    unittest.main()
