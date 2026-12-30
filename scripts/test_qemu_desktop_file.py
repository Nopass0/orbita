"""Offline validation of the cold desktop test. No third-party binaries required."""
from pathlib import Path
from types import SimpleNamespace
import hashlib
import json
import runpy
import tempfile
import unittest

API = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-file.py")))
BOOT = """Orbita OS: UEFI entry reached
desktop-volume: programs=1 deferred=true
desktop: builtin terminal opened window=1
"""
TRACE = BOOT + """packages: acquisition bytes=279234536 cluster=5 read_us=9900 finish_us=45 begin_us=1000
packages: read on demand bytes=279234536 cluster=5
native: Linux ring3 pid=1 calls=8 exit=0 load_ms=17 run_ms=6 peak_threads=1 unknown=0
desktop-reader: pid=1 status=0 bytes=279234536 metadata=4041 begin_us=11000 stopped_us=12300
packages: acquisition bytes=51363840 cluster=34092 read_us=7740 finish_us=5 begin_us=12700
packages: read on demand bytes=51363840 cluster=34092
desktop-source: reader=1 prefix=736 regions=3 imports=32767 system_bytes=51363840 checked_us=12600 loaded_us=20500 ready_us=22000
desktop: load wayland pid=2 mapping+image=4ms sdk_pages=0
desktop-source: queued pid=2 time_us=22120
linux: Wayland mapped private root sdk=0 network=offline name=Telegram elapsed_ms=297
linux: Wayland content 960x600 stride=3840 frame=1
source-window: frame_us=521910
linux: Wayland view presented 960x600 elapsed_ms=499
linux: Wayland first elapsed_ms=500 calls=70 timers=2 enosys=0 clients=1 protocol_errors=0 frames=1 releases=0 notices=0 last=none
desktop: native window opened wayland pid=2 mount_ms=502
linux: Wayland view updated after pointer input
"""


FIXTURE = "desktop-disk: fixture=tcg port=1 sectors=688128\n"
BEGIN = ("desktop-disk: stage=begin time_us=11000 metadata_commands=0 metadata_sectors=0 commands=0 "
         "sectors=0 reads=0 bytes=0 extents=0 errors=0 wait_ns=0 clock_ok=1\n")
CHECKED = ("desktop-disk: stage=checked time_us=12600 metadata_commands=12 metadata_sectors=344 "
           "commands=14 sectors=19 reads=9 bytes=4789 extents=1 errors=0 wait_ns=900000 clock_ok=1\n")
FIRST = ("desktop-disk: stage=first time_us=521910 metadata_commands=12 metadata_sectors=344 "
         "commands=15 sectors=27 reads=10 bytes=8885 extents=1 errors=0 wait_ns=2000000 clock_ok=1\n")
RANGES = (BOOT + FIXTURE + BEGIN + TRACE[TRACE.index("native: Linux "):]
          .replace("packages: acquisition bytes=51363840", CHECKED + "packages: acquisition bytes=51363840")
          .replace("linux: Wayland view presented", FIRST + "linux: Wayland view presented"))


class DesktopLaunch(unittest.TestCase):
    def test_reject_preparation_packages_and_early_launch(self):
        API["session_start"](BOOT)
        for wrong in (BOOT + BOOT, BOOT.replace("true", "false"), "",
                      BOOT + "packages: read on demand bytes=1", BOOT + "desktop-reader:",
                      BOOT + "native: Linux", BOOT + "desktop: load telegram"):
            with self.assertRaises(ValueError):
                API["session_start"](wrong)

    def test_match_both_pids_exactly_once_with_real_reader_intervals(self):
        summarize = API["summarize"]
        result = summarize(TRACE, .30)
        self.assertEqual((result["reader_us"], result["system_read_us"], result["mount_ms"]),
                         (1300, 7900, 502))
        self.assertEqual(result["acquisition_to_frame_us"], 520910)
        self.assertEqual(result["acquisition_to_queue_us"] + result["queue_to_frame_us"], 520910)
        for old, new in (("begin_us=1000", "begin_us=1500"), ("begin_us=12700", "begin_us=7000"),
                         ("packages: acquisition bytes=279", "packages: acquisition bytes=278"),
                         ("sdk_pages=0", "sdk_pages=1"), ("network=offline", "network=online"),
                         ("name=Telegram", "name=Alternate"), ("frames=1", "frames=0"),
                         ("protocol_errors=0", "protocol_errors=1"), ("enosys=0", "enosys=3"),
                         ("after pointer input", "before input"), ("frame_us=521910", "frame_us=10"),
                         ("pid=1", "pid=3"), ("metadata=4041", "metadata=0"),
                         ("pid=2", "pid=1"), ("imports=32767", "imports=1"),
                         ("loaded_us=20500", "loaded_us=11900"), ("regions=3", "regions=4"),
                         ("Wayland first ", "Wayland running "), ("prefix=736", "prefix=64"),
                         ("time_us=22120", "time_us=0")):
            with self.subTest(old=old), self.assertRaises(ValueError):
                summarize(TRACE.replace(old, new), .3)
        self.assertTrue({"Orbita OS panic", "Orbita OS: allocation failure"}.issubset(API["STOP"]))
        for extra in [*API["STOP"], "desktop-source: reader=", "desktop-reader:", TRACE]:
            with self.assertRaises(ValueError):
                summarize(TRACE + extra, .3)
        for delta in [0, .01, 1.01, float("nan")]:
            with self.assertRaises(ValueError):
                summarize(TRACE, delta)

    def test_protected_usb_requires_a_unique_native_boot_disk(self):
        usb = API["desktop_usb"]
        marker = (f"usb: protected BOT capacity={usb.CAPACITY} partition={usb.START} "
                  f"sectors={usb.SECTORS} lun=0 fixed=true wp=true\n")
        record = RANGES.replace(FIXTURE, "").replace("desktop-volume:", marker + "desktop-volume:")
        summarize = API["summarize"]
        result = summarize(record, .30, disk=True, usb=True)
        self.assertTrue(result["usb"]["write_protected"])
        self.assertEqual(result["disk"]["checked"]["bytes"], 4789)
        for bad in (RANGES, record + FIXTURE, record + marker, record.replace(marker, "") + marker,
                    record.replace("wp=true", "wp=false"), record.replace("lun=0", "lun=1"),
                    record.replace("fixed=true", "fixed=false"), record.replace("partition=2048", "partition=0"),
                    record.replace("programs=1", "programs=2"), record.replace("deferred=true", "deferred=false"),
                    record.replace("4789", "4790"), record + "desktop-usb: refused catalog\n"):
            with self.subTest(log=bad), self.assertRaises(ValueError):
                summarize(bad, .30, disk=True, usb=True)
        for options in ({}, {"disk": True}, {"usb": True}):
            with self.assertRaises(ValueError):
                summarize(record, .30, **options)

    def test_usb_medium_has_a_single_fat32_partition_and_never_opens_existing_files(self):
        import shutil
        import subprocess
        if not all(shutil.which(cmd) for cmd in ("mcopy", "mmd", "mkfs.fat")):
            self.skipTest("requires mtools and dosfstools")
        usb = API["desktop_usb"]
        sample = runpy.run_path(str(Path(__file__).with_name("test_make_live_usb.py")))["sample_efi"]
        with tempfile.TemporaryDirectory() as tmp:
            image, efi, program = [Path(tmp) / name for name in ("stick.img", "loader.efi", "source")]
            program.write_bytes(b"original bytes")
            efi.write_bytes(sample())
            with self.assertRaises(ValueError):
                usb.create(image, efi, [])
            self.assertFalse(image.exists())
            efi.write_bytes(sample() + b"usb: protected BOT capacity=")
            usb.create(image, efi, [(program, "/programs/App")])
            self.assertEqual(image.stat().st_size, usb.CAPACITY * 512)
            with self.assertRaises(FileExistsError):
                usb.create(image, efi, [])
            result = subprocess.check_output(["mcopy", "-i", usb.partition(image), "::/programs/App", "-"])
            self.assertEqual(result, program.read_bytes())

    def test_disk_counts_the_read_gate_before_one_visible_frame(self):
        summarize = API["summarize"]
        result = summarize(RANGES, .30, disk=True)
        self.assertEqual(result["disk"]["checked"]["bytes"], 4789)
        self.assertEqual(result["disk"]["first"]["bytes"], 8885)
        self.assertEqual(result["acquisition_to_frame_us"], 521910 - 11000)
        self.assertNotIn("source_read_us", result)
        with self.assertRaises(ValueError):
            summarize(RANGES, .30)
        for sample in (TRACE, RANGES + FIRST, RANGES + CHECKED, RANGES + FIXTURE,
                       RANGES.replace(CHECKED, "") + CHECKED, RANGES.replace(BEGIN, "") + BEGIN,
                       RANGES.replace(FIRST, "") + FIRST, RANGES.replace(FIXTURE, ""),
                       RANGES + "packages: read on demand bytes=279234536 cluster=5\n",
                       RANGES + "packages: acquisition bytes=279234536 cluster=5\n"):
            with self.assertRaises(ValueError):
                summarize(sample, .30, disk=True)
        for old, new in (("time_us=11000", "time_us=10000"), ("time_us=12600", "time_us=12500"),
                         ("bytes=0 extents", "bytes=1 extents"), ("reads=9", "reads=10"),
                         ("bytes=4789", "bytes=4788"), ("bytes=8885", "bytes=4789"),
                         ("bytes=8885", "bytes=279234536"), ("reads=10", "reads=8"),
                         ("sectors=27", "sectors=12"), ("sectors=27", "sectors=545400"),
                         ("commands=15", "commands=14"), ("reads=10", "reads=9"),
                         ("wait_ns=2000000", "wait_ns=0"), ("clock_ok=1", "clock_ok=0"),
                         ("errors=0 wait_ns", "errors=1 wait_ns"), ("fixture=tcg", "fixture=other"),
                         ("metadata_sectors=344 commands=15", "metadata_sectors=343 commands=15"),
                         ("wait_ns=2000000", "wait_ns=9999999999")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                summarize(RANGES.replace(old, new), .30, disk=True)
        API["session_start"](BOOT + FIXTURE)
        with self.assertRaises(ValueError):
            API["session_start"](BOOT + FIXTURE + BEGIN)

    def test_release_timing_requires_one_visible_change_and_one_post_read_live_ticket(self):
        summarize = API["summarize"]
        line = ("linux: Wayland response first at_press=3 at_release=4 first_commit=5 accepted_commit=6 "
                "release_read_ns=12 release_commit_ns=29 release_accepted_ns=70 possible_animation=1\n")
        self.assertNotIn("response", summarize(TRACE, .30))
        self.assertFalse(API["response_ready"](TRACE + line.rstrip()))
        self.assertTrue(API["response_ready"](TRACE + line))
        for base, disk in ((TRACE, False), (RANGES, True)):
            observation = summarize(base + line, .30, disk=disk, response=True)["response"]
            self.assertEqual(observation, dict(at_press=3, at_release=4, first_commit=5, accepted_commit=6,
                             release_read_ns=12, release_commit_ns=29, release_accepted_ns=70,
                             read_commit_ns=17, commit_accepted_ns=41, possible_animation=1))
        click = "linux: Wayland view updated after pointer input\n"
        for log in (TRACE, TRACE + line * 2, TRACE + line + "linux: Wayland response",
                    TRACE + line + click, TRACE.replace(click, line + click),
                    TRACE.replace(click, line), line + TRACE, TRACE.replace("releases=0", "releases=1") + line):
            with self.subTest(log=log), self.assertRaises(ValueError):
                summarize(log, .30, response=True)
        for old, new in (("at_press=3", "at_press=0"), ("at_press=3", "at_press=5"),
                         ("at_release=4", "at_release=5"), ("first_commit=5", "first_commit=7"),
                         ("accepted_commit=6", "accepted_commit=18446744073709551616"),
                         ("read_ns=12", "read_ns=0"), ("read_ns=12", "read_ns=30"),
                         ("read_ns=12", "read_ns=012"), ("accepted_ns=70", "accepted_ns=20"),
                         ("animation=1", "animation=0"), ("animation=1", "animation=1 extra"),
                         ("response first", "response running")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                summarize(TRACE + line.replace(old, new), .30, response=True)
        for expected, changed in ((False, .30), (True, .025)):
            with self.assertRaises(ValueError):
                summarize(TRACE + line, changed, response=expected)

    def test_scheduler_requires_real_opportunities_transfers_and_clicks_on_one_disk(self):
        response = ("linux: Wayland response first at_press=3 at_release=4 first_commit=5 accepted_commit=6 "
                    "release_read_ns=12 release_commit_ns=29 release_accepted_ns=70 possible_animation=1\n")
        histogram = "[" + ", ".join(["(0, 0)"] * 8) + "]"
        runtime = ("linux: Wayland runtime us first enter=10000 dispatch=26 service=23 rotate_timer=10 "
                   f"rotate_syscall=12 parked=4 forks=1 max_anon_bytes=32768 top={histogram}\n")
        header = ("linux: Wayland leader first turns=118 batches=12 limit=128\n"
                  "linux: Wayland local first calls=800\n")
        marker = "desktop: native window opened"
        def trial(mode):
            counts = "issued=8 matched=7 handed=4 leader=3" if mode else "issued=0 matched=0 handed=0 leader=0"
            sample = (f"linux: Wayland scheduler first repeat={mode} eligible=8 {counts} pairs={mode} "
                      "configure_main_us=8400 configure_workers_us=1500 queued_us=1200 "
                      "queued_full_us=600 peer_us=3700\n")
            misses = ("linux: Wayland misses first timer=0 stopped=0 deferred=0 invalid=0 failed=0 "
                      f"blocked=0 other=0 pid_tid={mode} tid_pid=0 pid_time=0 time_pid=0 "
                      "tid_time=0 time_tid=0 time_time=0 misc=0\n")
            return (RANGES.replace("calls=70", "calls=1000")
                    .replace(marker, header + sample + misses + runtime + marker) + response)
        def parse(text, mode="repeat", response=True):
            return API["summarize"](text, .26, disk=True, response=response, scheduler=mode)
        for policy, mode in (("plain", 0), ("repeat", 1)):
            log = trial(mode)
            parsed = parse(log, policy)
            self.assertEqual(parsed["scheduler"]["leader"], 3 * mode)
            self.assertEqual(parsed["scheduler"]["pid_tid"], mode)
            self.assertEqual(parsed["scheduler"]["pairs"], mode)
            line = next(row for row in log.splitlines(True) if "Wayland misses" in row)
            for invalid in (log.replace(line, ""), log.replace(line, line * 2),
                            log.replace(line, "") + line, log.replace(line, "dual " + line)):
                with self.assertRaises(ValueError):
                    parse(invalid, policy)
            self.assertEqual(parsed["runtime_us"]["enter"], 10000)
            self.assertNotIn("top", parsed["runtime_us"])
            self.assertEqual(parsed["response"]["release_accepted_ns"], 70)
            for other in (None, "plain" if mode else "repeat", "unknown"):
                with self.assertRaises(ValueError):
                    parse(log, other)
            for invalid in (log.replace(response, ""), log.replace(runtime, ""),
                            log.replace(runtime, runtime * 2), log.replace(header, header * 2),
                            log.replace(header, "dual " + header), log.replace(runtime, "") + runtime):
                with self.assertRaises(ValueError):
                    parse(invalid, policy)
        log = trial(1)
        rejected = log.replace("leader=3", "leader=0") + "unrelated diagnostic text\n"
        with self.assertRaisesRegex(ValueError, r"\(repeat\).*handed=4 leader=0") as failed:
            parse(rejected)
        self.assertIn("forks=1", str(failed.exception))
        self.assertIn("pid_tid=1", str(failed.exception))
        self.assertIn("pairs=1", str(failed.exception))
        missed = log.replace("matched=7 handed=4 leader=3", "matched=0 handed=0 leader=0")
        missed = missed.replace("pid_tid=1", "pid_tid=8").replace("pairs=1", "pairs=0")
        with self.assertRaisesRegex(ValueError, r"matched=0 .*pairs=0 .*pid_tid=8"):
            parse(missed)
        for category in ("timer", "stopped", "deferred", "failed", "blocked", "other"):
            altered = log.replace("pid_tid=1", "pid_tid=0").replace(category + "=0", category + "=1", 1)
            self.assertEqual(parse(altered)["scheduler"][category], 1)
        for count in (0, 7):
            paired = parse(log.replace("pairs=1", f"pairs={count}"))
            self.assertEqual(paired["scheduler"]["pairs"], count)
        with self.assertRaises(ValueError):
            parse(trial(0).replace("pairs=0", "pairs=1"), "plain")
        with self.assertRaises(ValueError):
            parse(log.replace("pid_tid=1", "pid_tid=0").replace("timer=0", "timer=1", 1)
                  .replace("timers=2", "timers=0"))
        with self.assertRaises(ValueError):
            parse(log.replace("pid_tid=1", "pid_tid=0").replace("invalid=0", "invalid=1"))
        self.assertNotIn("unrelated", str(failed.exception))
        self.assertNotIn("top=", str(failed.exception))
        with self.assertRaisesRegex(ValueError, "out-of-range scheduler counters"):
            parse(log.replace("issued=8", f"issued={2**64}"))
        with self.assertRaises(ValueError):
            parse(log.replace(response, ""), response=False)
        for old, new in (("eligible=8", "eligible=0"), ("issued=8", "issued=7"),
                         ("matched=7", "matched=9"), ("handed=4", "handed=8"),
                         ("pid_tid=1", "pid_tid=0"), ("pid_tid=1", "pid_tid=2"),
                         ("pid_tid=1", "pid_tid=01"), ("pid_tid=1", "pid_tid=1 extra"),
                         ("pairs=1", "pairs=8"), ("pairs=1", "pairs=-1"), ("misc=0", "misc=²"),
                         ("leader=3", "leader=0"), ("leader=3", "leader=5"),
                         ("turns=118", "turns=513"), ("batches=12", "batches=11"),
                         ("limit=128", "limit=256"), ("calls=800", "calls=490"),
                         ("calls=800", "calls=985"), ("calls=800", "calls=990"), ("peer_us=3700", "peer_us=8500"),
                         ("queued_us=1200", "queued_us=200"), ("queued_us=1200", "queued_us=1600"),
                         ("enter=10000", "enter=500"), ("enter=10000", "enter=600000"),
                         ("forks=1", "forks=0"), ("(0, 0)", "unknown"),
                         ("scheduler first", "scheduler running"), ("leader=3", "leader=3 extra=1"),
                         ("issued=8", "issued=08"), ("turns=118", "turns=0118")):
            with self.assertRaises(ValueError, msg=old):
                parse(log.replace(old, new))

    def test_fork_profile_proves_page_sharing_and_complete_timer_accounting(self):
        fork = API["fork_activity"]
        copy = ("linux: Wayland fork memory first cow=0 attempts=1 completed=1 us=17 "
                "reserved=5 zero=0 direct=3 cow_request=0 copy_lendable=5 copy_then_alias=2 "
                "copy_other_rw=1 copy_other=9\n")
        cow = copy.replace("cow=0", "cow=1").replace("cow_request=0", "cow_request=5").replace(
            "copy_lendable=5", "copy_lendable=0")
        shared = "linux: Wayland cow first pages=5 user_copy=1 user_promote=2 kernel_copy=0 kernel_promote=1\n"
        base = (TRACE + "linux: Wayland entry ns first leader_user=4 leader_system=1 workers_user=3 "
                "workers_system=4 children_user=2 children_system=0\n"
                "linux: Wayland timer samples first client=1 linker=0 libc=1 qt=0 text=0 wayland=0 other=0\n")
        self.assertEqual(fork(TRACE, None), {})
        self.assertEqual(fork(base + copy, "copy")["fork"]["copy_lendable"], 5)
        self.assertEqual(fork(base + cow + shared, "cow")["cow"]["pages"], 5)
        for log, policy in [(base + cow, "cow"), (base + copy, "cow"), (base + copy, None),
                            (base + copy + shared, "copy"), (base + copy + copy, "copy"),
                            (base + cow + shared.replace("pages=5", "pages=4"), "cow"),
                            (base + cow + shared.replace("user_copy=1", "user_copy=6"), "cow"),
                            (base + cow + shared.replace("user_copy=1", "user_copy=text"), "cow"),
                            (base.replace("timers=2", "timers=1") + copy, "copy"),
                            (base + copy.replace("attempts=1", "attempts=2"), "copy")]:
            with self.assertRaises(ValueError):
                fork(log, policy)

    def test_only_the_matching_authenticated_system_allocation_can_be_reused(self):
        stats = API["transfer_stats"]
        mark = "desktop-volume: verified_transfer=true\n"
        report = "packages: pipeline bytes=51363840 cluster=34092 callback_bytes=51118080\n"
        acquire = "packages: acquisition bytes=51363840 "
        window = "desktop: load wayland "
        trace = RANGES.replace(acquire, report + acquire).replace(window, mark + window)
        self.assertTrue(stats(trace, True)["verified_transfer"])
        self.assertEqual(stats(trace, True)["system_callback_bytes"], 51118080)
        self.assertEqual(stats(trace.replace("51118080", "0"), True)["system_callback_bytes"], 0)
        self.assertEqual(stats(RANGES, False), {})
        with self.assertRaises(ValueError):
            stats(trace, False)
        for invalid in (RANGES, trace + mark, trace + report, mark + RANGES,
                        trace.replace("51118080", "51363841"), trace.replace(report, "") + report,
                        trace.replace(mark, "") + mark, trace.replace(mark, mark.replace("true", "false")),
                        trace.replace("cluster=34092 callback", "cluster=34094 callback")):
            with self.assertRaises(ValueError):
                stats(invalid, True)

    def test_paired_usb_counts_must_match_the_contiguous_pinned_file_and_this_boot(self):
        stats = API["transfer_stats"]
        volume = "packages: acquisition bytes=51363840 "
        marked = "desktop-volume: verified_transfer=true\n"
        window = "desktop: load wayland "
        pair = "packages: usb observed commands=392 pairs=392 sectors=100320\n"
        report = "packages: pipeline bytes=51363840 cluster=34092 callback_bytes=51249152\n"
        trace = RANGES.replace(volume, pair + report + volume).replace(window, marked + window)

        def measure(log):
            return stats(log, True, protected=True, usb_pair=True)

        self.assertEqual(measure(trace)["system_usb"], dict(commands=392, pairs=392, sectors=100320))
        for bad in (trace.replace(pair, ""), trace + pair, trace.replace(pair, "") + pair,
                    trace.replace("51249152", "51314688"), trace.replace("100320", "100321"),
                    trace.replace("commands=392", "commands=784"), trace.replace("pairs=392", "pairs=0"),
                    trace.replace(marked, ""), trace.replace(pair, pair.rstrip() + " extra\n")):
            with self.assertRaises(ValueError):
                measure(bad)
        with self.assertRaises(ValueError):
            stats(trace, True, protected=True)
        with self.assertRaises(ValueError):
            stats(trace, True, usb_pair=True)
        with self.assertRaises(ValueError):
            stats(trace, False, protected=True, usb_pair=True)

    def test_protected_volume_overlaps_every_run_except_the_final_one(self):
        stats = API["transfer_stats"]
        report = "packages: pipeline bytes=51363840 cluster=34092 callback_bytes={}\n"
        acquire = "packages: acquisition bytes=51363840 "
        window = "desktop: load wayland "
        mark = "desktop-volume: verified_transfer=true\n"
        trace = RANGES.replace(acquire, report + acquire).replace(window, mark + window)
        for overlap in (51363840 - 65536, 51363840 - 512):
            self.assertEqual(stats(trace.format(overlap), True, protected=True)
                             ["system_callback_bytes"], overlap)
        for bad in (0, 51363840, 51363839, 51363840 - 65536 - 512):
            with self.assertRaises(ValueError):
                stats(trace.format(bad), True, protected=True)
        self.assertEqual(stats(RANGES, False, protected=True), {})

    def test_owner_accounting_is_bound_to_the_selected_kernel(self):
        activity = API["owner_activity"]
        self.assertEqual(activity(TRACE, "plain"), {})
        for mode, compact, count in [("profile", 0, 34), ("compact", 1, 24)]:
            record = (f"linux: Wayland owner first compact={compact} entries=10 checks={count} "
                      "check_ns=40 faults=2 resolve_ns=50\n")
            self.assertEqual(activity(record, mode)["owner"]["checks"], count)
            wrong = "compact" if mode == "profile" else "profile"
            for text, selected in [(record, "plain"), (record, wrong), ("", mode),
                                   (record * 2, mode), (record.replace("faults=2", "faults=1"), mode)]:
                with self.assertRaises(ValueError):
                    activity(text, selected)

    def test_stopped_owner_gdtr_requires_cpuid_cross_check_and_all_baseline_checks(self):
        activity = API["owner_activity"]
        line = ("linux: Wayland owner first compact=0 entries=10 checks=34 "
                "check_ns=40 faults=2 resolve_ns=50\n")
        proof = "linux: Wayland page gdtr first owner=1\n"
        record = line + proof
        self.assertEqual(activity(record, "gdtr"), dict(owner=dict(
            compact=0, entries=10, checks=34, check_ns=40, faults=2, resolve_ns=50, gdtr=True)))
        for mode in [None, "plain", "compact", "profile", "unknown"]:
            with self.assertRaises(ValueError):
                activity(record, mode)
        for invalid in [line, proof, proof + line, line + "other\n" + proof, record + proof,
                        record.replace("owner=1", "owner=0"),
                        record.replace("owner=1", "owner=01"),
                        record.replace("owner=1", "owner=1 extra"),
                        record.replace("compact=0", "compact=1").replace("checks=34", "checks=24"),
                        record.replace("check_ns=40", "check_ns=0"),
                        record.replace("resolve_ns=50", "resolve_ns=0"),
                        record.replace("checks=34", "checks=30").replace("faults=2", "faults=0")]:
            with self.assertRaises(ValueError):
                activity(invalid, "gdtr")

    def test_checkpoints_do_not_export_guest_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            API["checkpoints"](out)
            proof = out / "checkpoints.json"
            self.assertFalse(proof.exists())
            (out / "serial.log").write_text(BOOT + BEGIN + "PANIC: secret text\n")
            API["checkpoints"](out)
            events = json.loads(proof.read_text())
            self.assertTrue(events["command"] and events["stopped"])
            self.assertFalse(events["window"] or events["click"])
            self.assertTrue(all(type(v) is bool for v in events.values()))
            self.assertNotIn("secret", proof.read_text())

    def test_system_pages_are_read_only_after_admission_on_both_media(self):
        def counter(stage, timestamp, sectors=0, wait=0):
            return f"desktop-archive: stage={stage} time_us={timestamp} sectors={sectors} wait_ns={wait}\n"

        index = API["INDEX"][0]
        ready = f"desktop-volume: verified_index={index}\n"
        counts = (counter("begin", 11000), counter("checked", 12600), counter("first", 521910, 1024, 341000))
        raw = (RANGES.replace("bytes=51363840 cluster", f"bytes={index} cluster")
               .replace(BEGIN, BEGIN + counts[0]).replace(CHECKED, CHECKED + counts[1])
               .replace(FIRST, FIRST + counts[2]).replace("desktop: load wayland", ready + "desktop: load wayland"))
        usb = API["desktop_usb"]
        marker = (f"usb: protected BOT capacity={usb.CAPACITY} partition={usb.START} "
                  f"sectors={usb.SECTORS} lun=0 fixed=true wp=true\n")
        for via_usb in (True, False):
            seen = raw.replace(FIXTURE, "").replace("desktop-volume: programs", marker + "desktop-volume: programs") if via_usb else raw

            def read(log, disk=True, indexed=True):
                return API["summarize"](log, .22, disk=disk, usb=via_usb, indexed=indexed)

            summary = read(seen)
            self.assertEqual(summary["index_bytes"], index)
            self.assertEqual(summary["system_bytes"], API["SYSTEM"][0])
            self.assertEqual(summary["archive"]["first"], dict(sectors=1024, wait_ns=341000))
            for kwargs in (dict(disk=False), dict(indexed=False)):
                with self.assertRaises(ValueError):
                    read(seen, **kwargs)
            for bad in [seen + ready, seen + counts[2], seen.replace(ready, ""), seen.replace(ready, "") + ready,
                        seen.replace(ready, "desktop-volume: verified_index=1\n"),
                        seen.replace(counts[1], "") + counts[1],
                        seen.replace(counts[0], counter("begin", 11000, 1)),
                        seen.replace(counts[1], counter("checked", 12600, 2)),
                        seen.replace(counts[1], counter("checked", 12601)),
                        seen.replace(counts[2], counter("first", 521910)),
                        seen.replace(counts[2], counter("first", 521910, 2, 9999999999)),
                        seen.replace(counts[2], counter("first", 521910, 100320, 90)),
                        seen.replace(f"acquisition bytes={index}", "acquisition bytes=51363840"),
                        seen + "desktop-volume: verified_transfer=true\n",
                        seen + "packages: read on demand bytes=51363840 cluster=7\n"]:
                with self.assertRaises(ValueError):
                    read(bad)
        for extra in (counts[0], ready):
            with self.assertRaises(ValueError):
                API["session_start"](BOOT + extra)

    def test_only_actual_same_frame_archive_batches_can_satisfy_the_selected_policy(self):
        index = API["INDEX"][0]
        start = "desktop-archive: stage=begin time_us=11000 sectors=0 wait_ns=0\n"
        checked = "desktop-archive: stage=checked time_us=12600 sectors=0 wait_ns=0\n"
        first = "desktop-archive: stage=first time_us=521910 sectors=1024 wait_ns=341000\n"
        ready = f"desktop-volume: verified_index={index}\n"
        raw = (RANGES.replace("bytes=51363840 cluster", f"bytes={index} cluster")
               .replace(BEGIN, BEGIN + start).replace(CHECKED, CHECKED + checked)
               .replace(FIRST, FIRST + first).replace("desktop: load wayland", ready + "desktop: load wayland"))
        tag = ("desktop-archive-io: first time_us=521910 batch=1 metadata_commands=4 metadata_sectors=128 "
               "commands=4 sectors=896 reads=4 bytes=458752 extents=1 large_commands=1 large_sectors=512 errors=0\n")
        small = (tag.replace("batch=1", "batch=0").replace(" commands=4", " commands=7")
                 .replace(" reads=4", " reads=7").replace("large_commands=1 large_sectors=512",
                                                       "large_commands=0 large_sectors=0"))

        def read(marker, mode="batch"):
            return API["summarize"](raw.replace(first, first + marker), .22, disk=True,
                                    indexed=True, archive_io=mode)["archive_io"]

        self.assertEqual(read(tag)["commands"], 4)
        self.assertEqual(read(small, "plain")["commands"], 7)
        for marker in ("", small, tag + tag, tag + "desktop-archive-io: ", tag.replace("first", "other"),
                       tag.replace("time_us=521910", "time_us=521911"), tag.replace("bytes=45", "bytes=35"),
                       tag.replace("large_commands=1", "large_commands=0"),
                       tag.replace("large_sectors=512", "large_sectors=520"),
                       tag.replace("large_sectors=512", "large_sectors=128"),
                       tag.replace("reads=4", "reads=5"), tag.replace("errors=0", "errors=1"),
                       tag.replace("metadata_sectors=128", "metadata_sectors=120"),
                       tag.replace("batch=1", "batch=01"), tag.replace("extents=1", "extents=0"),
                       tag.replace("errors=0", "errors=0 extra")):
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                read(marker)
        for mode in (None, "plain", "invalid"):
            with self.assertRaises(ValueError):
                read(tag, mode)
        with self.assertRaises(ValueError):
            API["summarize"](raw + tag, .22, disk=True, indexed=True, archive_io="batch")
        with self.assertRaises(ValueError):
            API["summarize"](RANGES + tag, .22, disk=True, archive_io="batch")
        with self.assertRaises(ValueError):
            API["session_start"](BOOT + tag)

    def test_device_counters_require_one_read_only_program_disk(self):
        def stats(*rows):
            def call(name):
                self.assertEqual(name, "query-blockstats")
                return rows
            return API["media_stats"](SimpleNamespace(call=call))
        good = {"device": "pkg", "stats": dict(rd_bytes=512, wr_bytes=0, wr_operations=0)}
        boot = {"device": "boot", "stats": dict(rd_bytes=65536, wr_bytes=512, wr_operations=1)}
        self.assertEqual(stats(good, boot), 512)
        for rows in ([], [boot], [good, good], [dict(boot, device="pkg")],
                     [dict(good, stats=dict(good["stats"], wr_operations=1))],
                     [dict(good, stats=dict(good["stats"], wr_bytes=512))]):
            with self.assertRaises(ValueError):
                stats(*rows)

    def test_unexpected_input_never_reaches_the_disk_builder(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "input"
            source.write_bytes(b"abc")
            pin = (3, hashlib.sha256(b"abc").hexdigest())
            API["validate"](source, pin)
            link = source.with_name("link")
            link.symlink_to(source)
            with self.assertRaises(ValueError):
                API["validate"](link, pin)
            source.write_bytes(b"abd")
            with self.assertRaises(ValueError):
                API["validate"](source, pin)
            with self.assertRaises(ValueError):
                API["medium"](source.with_name("packages.img"), source, source)
            self.assertFalse(source.with_name("packages.img").exists())


if __name__ == "__main__":
    unittest.main()
