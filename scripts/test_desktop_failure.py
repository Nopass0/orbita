"""Failure details must be closed numeric observations of one stopped job."""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest

import desktop_failure as failure
from test_desktop_release import LOAD, EXIT, WINDOW, TRIAL

ROW = ("usb-failure: pid=2 error=1 calls=1930 unsupported=1 children=1 clients=0 protocol=0 "
       "commits=0 opened=4 used=4 opens=4 read=0 mapped=44655040 terminal=2 "
       "recent=1/1/0/1 errors=1/257/2/3 files=1/1/0")
EVENTS = " missing=3/444/1 child_fault=3/1/4/2/1/5/0/0/0 main_fault=1/1/2/0/0/5/1/5/14"
DETAILS = (" missing=1/444/1 child_fault=3/1/2/0/0/5/1/19/1/1 main_fault=1/1/2/0/0/5/1/1/19/2"
           " ce=4/257/2/1,3/59/2/1 cf=1/1/0,2/9/2")
FAULT = EXIT.replace("exit=1 ", "exit=139 ")


class PrimaryProtection(unittest.TestCase):
    def test_mp_is_a_known_policy_of_the_last_visible_main_denial(self):
        calls = "1/10/13/1,1/10/13/2,2/10/13/1,3/10/13/1,4/10/13/1"
        row = ROW.replace("1/257/2/3", calls) + DETAILS
        for code, why in enumerate(("writable_code", "no_exec", "shared_ceiling", "read_only", "filter"), 1):
            result = failure.parse(row + f" mp={code}", {"pid": 2})
            self.assertEqual(result["protection"], {"error_index": 1, "reason": why})
        self.assertNotIn("protection", failure.parse(row, {"pid": 2}))
        for tail in ("0", "6", "-1", "02", "text", "1 mp=2"):
            with self.assertRaises(ValueError):
                failure.parse(row + " mp=" + tail, {"pid": 2})
        for invalid in (row.replace("1/10/13/", "1/10/12/"), row.replace("1/10/13/", "2/10/13/"),
                        row.replace("1/10/13/", "1/9/13/"), ROW + EVENTS, ROW):
            with self.assertRaises(ValueError):
                failure.parse(invalid + " mp=1", {"pid": 2})


class OriginAssets(unittest.TestCase):
    @unittest.skipUnless(sys.platform == "linux", "checks Linux symlinkat and readlinkat")
    def test_private_lock_outcomes_match_real_host_links_without_confusing_them_with_asset_opens(self):
        with tempfile.TemporaryDirectory() as root:
            with self.assertRaises(FileNotFoundError):
                os.readlink(Path(root) / "SingletonLock")
            os.symlink("test-owner", Path(root) / "SingletonLock")
            directory = os.open(root, os.O_DIRECTORY | os.O_RDONLY)
            try:
                self.assertEqual(os.readlink("SingletonLock", dir_fd=directory), "test-owner")
                with self.assertRaises(FileExistsError):
                    os.symlink("other", "SingletonLock", dir_fd=directory)
            finally:
                os.close(directory)
        report = failure.origin_assets("32768/32768/32768/32768/0", 4)
        self.assertEqual(report, dict(stat=[], open=[], missing=[], denied=[], other_error=[],
                                      singleton_lock=["read", "created", "absent", "occupied"]))
        with self.assertRaises(ValueError):
            failure.origin_assets("32768/32768/32768/32768/0", 3)

    def test_child_reporter_exec_is_separate_from_file_and_lock_results(self):
        for bits, status in [(4096, "missing"), (32768, "accepted"), (36864, "error")]:
            base = "0/1/0/0/0/"
            observed = failure.origin_assets(base + str(bits), 2)
            self.assertEqual(observed["reporter_exec"], [status])
            self.assertEqual(observed["open"], ["app_archive"])
            self.assertNotIn("singleton_lock", observed)
            self.assertNotIn("access", observed)
            both = failure.origin_assets(base + str(bits | 16), 3)
            self.assertEqual(both["access"], ["crash_reporter"])
            with self.assertRaises(ValueError):
                failure.origin_assets(base + str(bits), 1)
            with self.assertRaises(ValueError):
                failure.origin_assets("1/0/0/0/0/" + str(bits), 5)

    def test_profile_mkdir_uses_a_tag_but_never_counts_it_as_another_call(self):
        fields = failure.origin_assets("4096/4096/4096/4096/4096", 4)
        self.assertEqual(fields["profile_mkdir"], ["configuration", "profile", "logs", "error"])
        self.assertEqual(fields["missing"], [])
        self.assertEqual(fields["denied"], [])
        self.assertEqual(fields["other_error"], [])
        for raw in ("4096/0/0/0/0", "0/0/4096/0/0", "1/0/0/4096/0", "4096/4096/0/0/0/4096",
                    "4096/4096/4096/4096/4096"):
            with self.assertRaises(ValueError):
                failure.origin_assets(raw, 3)

    def test_first_mkdir_failure_has_one_fixed_reason_and_one_stage(self):
        for stage, part in enumerate(("configuration", "profile", "logs")):
            reasons = ("missing_parent", "denied", "not_directory", "other_error")
            for code, reason in enumerate(reasons, 1):
                bits = (4 * stage + code) * 65536 + 4096
                observation = failure.origin_assets(f"4096/0/0/0/{bits}", 1)
                self.assertEqual(observation["profile_mkdir"], [f"{part}_{reason}"])
                self.assertEqual(observation["other_error"], [])
        outcome = failure.origin_assets("4096/4096/4096/4096/593920", 4)
        self.assertEqual(outcome["profile_mkdir"],
                         ["configuration", "profile", "logs", "logs_missing_parent"])
        for raw in ("4096/0/0/0/65536", "0/0/0/0/69632", "4096/0/0/0/856064",
                    "4096/0/0/69632/0", "4096/0/0/0/4096/69632"):
            with self.assertRaises(ValueError):
                failure.origin_assets(raw, 3)

    def test_profile_modules_have_distinct_bounded_classes(self):
        fields = failure.origin_assets("0/128/24576/0/32768/24576", 6)
        self.assertEqual(fields["open"], ["updater_addon"])
        self.assertEqual(fields["missing"], ["profile_module", "profile_addon"])
        self.assertEqual(fields["access"], fields["missing"])
        self.assertEqual(fields["singleton_lock"], ["other_error"])
        self.assertEqual(fields["other_error"], [])
        for raw in ("0/0/0/0/0/32768", "0/0/0/0/0/49152", "8192/65536/0/0/0", "4096/0/0/0/32768"):
            with self.subTest(value=raw), self.assertRaises(ValueError):
                failure.origin_assets(raw, 12)

    def test_access_masks_cover_only_successful_probes_without_inventing_opens(self):
        row = ROW.replace("1/257/2/3", "1/10/13/1") + DETAILS
        for base in (row, row + " mp=1"):
            fields = failure.parse(base + " assets=0/0/136/0/0/1", {"pid": 2})["origin_assets"]
            self.assertEqual(fields, dict(stat=[], open=[], missing=["build_info", "updater_addon"],
                                          denied=[], other_error=[], access=["app_archive"]))
        self.assertEqual(failure.origin_assets("0/0/0/0/0/128", 1)["access"], ["updater_addon"])
        # The access word can also contain a reporter result, but only
        # after a confirmed archive open.
        with self.assertRaises(ValueError):
            failure.parse(row + " assets=1/0/0/0/0/4096", {"pid": 2})
        for suffix in ("0", "01", "65536", "1/2", "private", "-1"):
            with self.subTest(value=suffix), self.assertRaises(ValueError):
                failure.parse(row + " assets=1/1/0/0/0/" + suffix, {"pid": 2})
        with self.assertRaises(ValueError):
            failure.origin_assets("0/1/0/0/0/1", 1)


    def test_masks_require_a_complete_same_job_receipt_and_disclose_only_categories(self):
        row = ROW.replace("1/257/2/3", "1/10/13/1") + DETAILS
        field = " assets=1/1/128/16/512"
        for base in (row, row + " mp=1"):
            received = failure.parse(base + field, {"pid": 2})
            self.assertEqual(received["origin_assets"], dict(
                stat=["app_archive"], open=["app_archive"], missing=["updater_addon"],
                denied=["crash_reporter"], other_error=["other_addon"]))
        self.assertNotIn("origin_assets", failure.parse(row, {"pid": 2}))
        for suffix in ("", "1/0/0/0", "1/1/0/0/0/0", "0/0/0/0/0", "1/4096/0/0/0", "0/00/0/0/1",
                       "1/2/3/4/private", "1/0/0/0/0 mp=1", "1/0/0/0/0" + field):
            with self.assertRaises(ValueError):
                failure.parse(row + " assets=" + suffix, {"pid": 2})
        for base, pid in ((row, 3), (ROW, 2), (ROW + EVENTS, 2), (row.replace("calls=1930", "calls=4"), 2)):
            with self.assertRaises(ValueError):
                failure.parse(base + field, {"pid": pid})


class KernelStop(unittest.TestCase):
    def test_kernel_cpu_fault_exports_only_vector_and_stops_before_diagnostics(self):
        for name, vector in failure.VECTORS_X86.items():
            address = " cr2=0xcafe" if vector == 14 else ""
            row = f"Orbita OS FAULT: {name} rip=0xfeed{address} err=0x2 cs=0x8 rsp=0xabc"
            for extra in ("", "\r\nstack=private", " code=private\r\nPANIC:"):
                log = LOAD + row + extra
                self.assertEqual(failure.kernel_stop(log), (LOAD, dict(kind="cpu", vector=vector)))
                with self.assertRaisesRegex(ValueError, "kernel fault"):
                    TRIAL["observe"]("", log)
            self.assertEqual(failure.kernel_stop(LOAD + "PANIC: " + row), (LOAD, dict(kind="panic")))
            for cs in ("0x1b", "0x2b", "0x80", "0x8000", "0x83"):
                user = LOAD + row.replace("cs=0x8", "cs=" + cs) + "\r\n" + WINDOW
                self.assertEqual(failure.kernel_stop(user), (user, None))
                self.assertEqual(TRIAL["observe"]("", user)["mount_ms"], 23)
        private = LOAD + "Orbita OS FAULT: private user task\r\n" + WINDOW
        self.assertEqual(failure.kernel_stop(private), (private, None))
        self.assertEqual(TRIAL["observe"]("", private)["mount_ms"], 23)

    def test_only_complete_bounded_allocation_layouts_contribute_numbers(self):
        start = "Orbita OS: allocation failure "
        for size, align in ((1, 1), (200000, 4096), ((1 << 63)-1, 1)):
            line = f"{start}size={size} align={align}\r\n"
            self.assertEqual(failure.kernel_stop(LOAD+line+WINDOW),
                             (LOAD, dict(kind="allocation", size=size, align=align)))
        for bad in ("", "size=4 align=4", "size=01 align=8\n", "size=4 align=0\n",
                    "size=7 align=3\n", "size=6 align=2 private\n",
                    f"size={(1 << 63)-1} align=2\n", f"size={1 << 64} align=4\n"):
            self.assertEqual(failure.kernel_stop(LOAD+start+bad), (LOAD, dict(kind="allocation")))

    def test_kernel_halt_precedes_later_report_text_and_is_always_fatal(self):
        self.assertEqual(failure.kernel_stop(LOAD+WINDOW), (LOAD+WINDOW, None))
        for mark, kind in failure.KERNEL_FAULTS.items():
            log = LOAD+WINDOW+mark+" private details PANIC: key\n"+EXIT
            self.assertEqual(failure.kernel_stop(log), (LOAD+WINDOW, dict(kind=kind)))
            with self.assertRaisesRegex(ValueError, "kernel fault"):
                TRIAL["observe"]("", log)


def parse(text):
    return failure.parse(text, dict(pid=2))


class LaunchStop(unittest.TestCase):
    def test_presented_window_failure_follows_matching_abnormal_wait(self):
        observe = TRIAL["observe"]
        wait = ("usb-wait: pid=2 error=1 children=1 protocol=0 exit_call=0 reaped=1 "
                "api=1 copied=1 exec=0 status=32512\n")
        stop = (ROW.replace("usb-failure:", "usb-window-stop:").replace("clients=0", "clients=2")
                .replace("commits=0", "commits=3") + DETAILS.replace("main_fault=1/1", "main_fault=1/4") + "\n")
        ready = LOAD + WINDOW
        job = observe("", ready + wait + stop + FAULT)
        self.assertEqual(job["window_stop"]["main_fault"]["phase"], "committed")
        self.assertEqual(job["window_stop"]["main_fault"]["kind"], "general_protection_idt3")
        self.assertEqual(job["wait"]["child_exit"], 127)
        self.assertNotIn("failure", job)
        for bad in (LOAD + stop, ready + stop, ready + wait + stop + stop,
                    ready + wait + stop + EXIT, ready + wait + FAULT + stop,
                    ready + wait.replace("error=1", "error=0") + stop):
            with self.assertRaises(ValueError):
                observe("", bad)
        for key, wrong in (("pid=2", "pid=3"), ("clients=2", "clients=0"), ("commits=3", "commits=0"),
                           ("children=1", "children=0"), ("protocol=0", "protocol=1"),
                           ("error=1", "error=0"), ("calls=1930", "path=private")):
            with self.assertRaises(ValueError):
                observe("", ready + wait + stop.replace(key, wrong))


    def test_window_wait_reports_closed_protocol_categories_only(self):
        prefix = LOAD + WINDOW + ("usb-wait: pid=2 error=0 children=0 protocol=1 exit_call=231 "
                                  "reaped=0 api=0 copied=0 exec=0 status=0 reject=")
        observe = TRIAL["observe"]
        result = observe("", prefix + "17/4/4\n" + EXIT)
        self.assertEqual(result["wait"]["first_rejection"],
                         dict(interface="xdg_surface", opcode=4, reason="shell_or_stale_serial"))
        other = observe("", prefix + "0/0/7\n" + EXIT)
        self.assertEqual(other["wait"]["first_rejection"]["reason"], "send")
        for index, name in enumerate(("xdg_positioner", "xdg_popup", "wl_data_device_manager",
                                      "wl_data_device", "wl_data_source", "wl_data_offer"), 21):
            event = observe("", prefix + f"{index}/0/15\n" + EXIT)
            self.assertEqual(event["wait"]["first_rejection"]["interface"], name)
        for wrong in ("", "1/1/1/1", "27/4/4", "17/33/3", "17/0/16", "0/1/1",
                      "17/2/1 reject=15/1/1", "17/12/path", "-1/2/1", "2/00/1"):
            with self.assertRaises(ValueError):
                observe("", prefix + wrong + "\n" + EXIT)
        with self.assertRaises(ValueError):
            observe("", prefix.replace("protocol=1", "protocol=0") + "17/4/4\n" + EXIT)

    def test_completed_window_separates_child_status_and_parent_exit(self):
        observe = TRIAL["observe"]
        row = ("usb-wait: pid=2 error=0 children=0 protocol=0 exit_call=231 reaped=1 "
               "api=1 copied=1 exec=1 status=512\n")
        before = LOAD + WINDOW
        job = observe("", before + row + EXIT)
        self.assertEqual(job["exit"], 1)
        self.assertEqual(job["wait"]["child_exit"], 2)
        self.assertNotIn("child_signal", job["wait"])
        fault = observe("", before + row.replace("status=512", "status=11") + EXIT)
        self.assertEqual(fault["wait"]["child_signal"], 11)
        self.assertNotIn("child_exit", fault["wait"])
        empty = ("usb-wait: pid=2 error=0 children=0 protocol=0 exit_call=0 reaped=0 "
                 "api=0 copied=0 exec=0 status=0\n")
        self.assertNotIn("child_exit", observe("", before + empty + EXIT)["wait"])
        for log in (LOAD + row, before + row + row, before + EXIT + row,
                    before + empty.replace("copied=0", "copied=1"),
                    before + row.replace("status=512", "status=513"),
                    before + row.replace("exit_call=231", "exit_call=59"),
                    before + row.replace("pid=2", "pid=3"),
                    before + row.replace("reaped=1", "reaped=0"),
                    before + row.replace("api=1", "api=3"),
                    before + row.replace("status=512", "status=65536"),
                    before + row.replace("exec=1", "exec=2"),
                    before + row.rstrip() + " extra=123\n"):
            with self.assertRaises(ValueError):
                observe("", log)

    def test_child_io_counts_preserve_the_original_wait_and_never_replace_it(self):
        wait = ("usb-wait: pid=2 error=0 children=0 protocol=0 exit_call=231 reaped=1 "
                "api=1 copied=1 exec=1 status=33280")
        io = " io=1/0/2/97/1/2/1/0/2/9/2/1/1/1"
        observe = TRIAL["observe"]
        before = LOAD + WINDOW + wait
        legacy = observe("", before + "\n" + EXIT)
        job = observe("", before + io + "\r\n" + EXIT)
        self.assertEqual(job["wait"], legacy["wait"])
        self.assertEqual(job["wait"]["child_exit"], 130)
        self.assertEqual(job["child_io"]["datagram"], dict(calls=2, first_errno=97))
        self.assertEqual(job["child_io"]["resolver"], dict(calls=1, first_errno=2))
        self.assertEqual(job["child_io"]["enospc"], 2)
        self.assertNotIn("child_io", legacy)
        saturated = observe("", before + " io=65535/255" + "/0" * 12 + "\n")
        self.assertEqual(saturated["child_io"]["stream"]["calls"], 65535)
        for malformed in (io + io, io[:-2], io + "/0", io + " private", io.replace("97", "254"),
                          io.replace("2/97", "0/97"), io.replace("2/97", "65536/97"),
                          io.replace("2/97", "02/97"), " io=0" + "/0" * 13):
            with self.assertRaises(ValueError):
                observe("", before + malformed + "\n")
        with self.assertRaises(ValueError):
            observe("", before.replace("exec=1", "exec=0") + io + "\n")

    def test_allocations_report_a_closed_operation_set_and_bounded_sizes(self):
        wait = ("usb-wait: pid=2 error=0 children=0 protocol=0 exit_call=231 reaped=1 "
                "api=1 copied=1 exec=1 status=33280")
        io = " io=6/0/6/0/1/0/0/0/0/0/0/0/0/3"
        observe = TRIAL["observe"]
        before = LOAD + WINDOW + wait
        legacy = observe("", before + io + "\n" + EXIT)
        sample = " oom=1154/1/10/4/256/2/64/65"
        job = observe("", before + io + sample + "\n" + EXIT)
        self.assertEqual(job["wait"], legacy["wait"])
        self.assertNotIn("allocation", legacy["child_io"])
        self.assertEqual(job["child_io"]["allocation"], dict(
            operations=["mmap_anon", "write", "truncate"], first="mmap_anon",
            last="truncate", requested_mib=4, free_heap_mib=256, resident_mib=2,
            file_growth=dict(capacity_mib=64, extent_mib=65)))
        unknown = observe("", before + io + " oom=4/2/2/65535/65535/65535/0/0\n")
        self.assertIsNone(unknown["child_io"]["allocation"]["free_heap_mib"])
        self.assertNotIn("file_growth", unknown["child_io"]["allocation"])
        for bad in ("", "0/0/0/0/0/0/0/0", "32768/15/15/0/0/0/0/0",
                    "128/7/1/0/0/0/0/0", "128/7/7/0/0/0/7/6",
                    "128/7/7/0/0/0/7/513", "4/2/2/7/0/0/64/65",
                    "64/6/6/65535/0/0/0/0", "129/7/7/0/0/65536/0/0",
                    "129/7/7/0/00/0/0/0", "1/0/0/0/0/0/0/0/0", "private"):
            with self.assertRaises(ValueError):
                observe("", before + io + " oom=" + bad + "\n")
        for bad in (sample, io + sample + sample, io[:-1] + "0" + sample,
                    io[:-1] + "2" + sample, io + sample.replace("/10/", "/1/")):
            with self.assertRaises(ValueError):
                observe("", before + bad + "\n")

    def test_blocks_keep_only_bounded_peaks_and_saturating_counters(self):
        wait = ("usb-wait: pid=2 error=0 children=0 protocol=0 exit_call=231 reaped=1 "
                "api=1 copied=1 exec=1 status=33280")
        io = " io=6/0/6/0/1/0/0/0/0/0/0/0/0/2"
        zero = " io=" + "/".join(["0"] * 14)
        marker = " blocks="
        sample = marker + "8192/12/65535/1/1/0/0/0/0/2/0"
        oom = " oom=128/7/7/1/695/200/184/185"
        before = LOAD + WINDOW + wait
        observe = TRIAL["observe"]
        legacy = observe("", before + io + oom + "\n" + EXIT)
        self.assertNotIn("blocks", legacy["child_io"])
        job = observe("", before + io + oom + sample + "\n" + EXIT)
        self.assertEqual(job["child_io"]["allocation"], legacy["child_io"]["allocation"])
        self.assertEqual(job["child_io"]["blocks"], dict(
            physical_peak_64k=8192, heap_peak_64k=12, physical_limit=65535, frame_reserve=1,
            short_batch=1, heap_limit=0, heap_reserve=0, heap_allocation=0,
            missing_owner=0, split_heap=2, other=0))
        self.assertEqual(observe("", before + zero + sample + "\n")["child_io"]["blocks"],
                         job["child_io"]["blocks"])
        for bad in ("", "0/0/0/0/0/0/0/0/0/0/0", "8193/1/0/0/0/0/0/0/0/0/0",
                    "1/8193/0/0/0/0/0/0/0/0/0", "8192/1/65536/0/0/0/0/0/0/0/0",
                    "1/1/1/0/0/0/0/0/0/0/0", "1/1/0/0/0/1/0/0/0/0/0",
                    "1/0/0/0/0/0/0/0/0/1/0", "1/1/-1/0/0/0/0/0/0/1/0",
                    "1/1/0/0/0/0/0/0/0/0", "1/1/0/0/0/0/0/0/0/0/0/1",
                    "1/1/0/0/0/0/0/0/0/0/0 path=private", "secret"):
            with self.assertRaises(ValueError):
                observe("", before + io + marker + bad + "\n")
        for bad in (sample, io + sample + sample, io + sample + oom, zero + sample + oom):
            with self.assertRaises(ValueError):
                observe("", before + bad + "\n")

    def test_primary_exec_metadata_requires_a_consumed_clean_helper_exit(self):
        wait = ("usb-wait: pid=2 error=0 children=0 protocol=0 exit_call=231 reaped=1 "
                "api=1 copied=1 exec=1 status=0")
        before = LOAD + WINDOW + wait
        io = " io=5/0/5/0/1/0/0/0/0/0/0/0/0/0 blocks=8192/1167/1167/0/0/0/0/0/0/0/0"
        sample = " next=1/1/13/13/4/184/2/5/1/2/2"
        observe = TRIAL["observe"]
        old = observe("", before + io + "\n" + EXIT)
        job = observe("", before + io + sample + "\n" + EXIT)
        self.assertEqual(job["wait"].pop("next"), dict(
            attempts=1, first_api="execve", first_errno=13, last_errno=13,
            first_target="private_blocks", size_mib=184, executable_mode=True,
            lookups=5, failed_lookups=1, last_failed_lookup="stat", lookup_errno=2))
        self.assertEqual(job, old)
        row = observe("", before + " next=0/0/0/0/0/0/0/2/1/3/13\n")["wait"]["next"]
        self.assertIsNone(row["first_target"])
        self.assertEqual(row["last_failed_lookup"], "access")
        row = observe("", before + " next=2/2/38/255/0/0/0/2/1/3/13\n")["wait"]["next"]
        self.assertEqual(row["first_api"], "execveat")
        for bad in ("", "0/0/0/0/0/0/0/0/0/0/0", "1/0/13/13/4/2/1/0/0/0/0",
                    "0/1/0/0/0/0/0/0/0/0/0", "0/0/0/0/4/2/1/1/0/0/0",
                    "1/1/13/2/4/2/1/0/0/0/0", "1/2/13/13/4/2/1/0/0/0/0",
                    "1/1/0/0/0/2/1/0/0/0/0", "1/1/0/0/4/513/1/0/0/0/0",
                    "1/1/134/134/4/2/2/0/0/0/0", "1/1/0/0/8/0/0/1/2/1/2",
                    "1/1/0/0/8/0/0/1/1/1/0", "1/1/0/0/8/0/0/1/1/0/2",
                    "1/1/0/0/8/0/0/1/1/2/134", "65536/1/0/0/8/0/0/0/0/0/0",
                    "1/1/0/0/8/0/0/1/1/2/-1", "1/1/0/0/8/0/0/1/1/2/2 name=private"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                observe("", before + " next=" + bad + "\n")
        for bad in (before + sample + sample, before + sample + io,
                    before.replace("exec=1", "exec=0") + sample,
                    before.replace("status=0", "status=256") + sample):
            with self.assertRaises(ValueError):
                observe("", bad + "\n")

    def test_nested_wait_preserves_a_failed_exec_and_an_independent_exit(self):
        observe = TRIAL["observe"]
        base = LOAD + ROW + DETAILS + "\n"
        line = ("usb-child: pid=2 recent=3/247/0/1 proc=1/4,2/0 waited=2/1/0/32512/1 "
                "calls=3/59/13/1,3/231/0/1 failed=3/59/13/1")
        fault = observe("", base + line + "\n" + FAULT)["failure"]["child_fault"]
        self.assertEqual(fault["waited"]["child_exit"], 127)
        self.assertEqual(fault["waited"]["last_request"], "self_link")
        self.assertEqual(fault["waited"]["errors"], [[3, 59, 13, 1]])
        self.assertEqual(fault["recent"], [[3, 247, 0, 1]])
        other = observe("", base + line.replace("32512/1", "11/7") + "\n" + FAULT)
        self.assertEqual(other["failure"]["child_fault"]["waited"]["child_signal"], 11)
        for bad in ("32512/9", "65/1", "65536/1", "0/1/extra", "256/1/secret"):
            with self.assertRaises(ValueError):
                observe("", base + line.replace("32512/1", bad) + "\n")
        for bad in (line.replace("calls=3", "calls=1"), line.replace("waited=2", "waited=0"),
                    line + " path=secret", line.split(" failed")[0], line.replace("failed=", "data="),
                    line.replace("failed=", "failed=" + "3/59/13/1," * 4)):
            with self.assertRaises(ValueError):
                observe("", base + bad + "\n")

    def test_stopped_child_companion_is_bounded_and_belongs_to_the_same_snapshot(self):
        observe = TRIAL["observe"]
        base = LOAD + ROW + DETAILS + "\n"
        line = "usb-child: pid=2 recent=3/257/0/1,3/217/0/3,4/1/0/1 proc=1/4,2/0"
        result = observe("", base + line + "\n" + FAULT)
        child = result["failure"]["child_fault"]
        self.assertEqual(child["proc"], [[1, "descriptors"], [2, None]])
        self.assertEqual(child["recent"][1], [3, 217, 0, 3])
        self.assertNotIn("proc", observe("", base + line)["failure"]["child_fault"])
        for bad in (line.replace("pid=2", "pid=3"), line.replace("3/217", "1/217"),
                    line.replace("3/217/0/3", "3/217/0/0"), line.replace("2/0", "2/9"),
                    line.replace("1/4,2/0", "1/0,2/0"), line.replace("1/4,2/0", "1/4,1/0"),
                    line.replace("recent=", "recent=" + "4/1/0/1,"*8),
                    line.replace("proc=", "proc=" + "2/1,"*7), line + " private=1",
                    line.replace("1/4", "1/private")):
            with self.assertRaises(ValueError):
                observe("", base + bad + "\n")
        for before in (LOAD, base + FAULT, base + line + "\n"):
            with self.assertRaises(ValueError):
                observe("", before + line + "\n")

    def test_first_missing_uses_an_independent_history_and_two_owners(self):
        old = parse(ROW)
        self.assertNotIn("missing", old)
        observe = TRIAL["observe"]
        wire = ROW + EVENTS
        self.assertEqual(observe("", LOAD + wire), {"pid": 2, "mapping_ms": 17})
        job = observe("", LOAD + wire + "\n" + FAULT)
        data = job["failure"]
        self.assertEqual({k: data[k] for k in old}, old)
        self.assertEqual(data["missing"], dict(role="child_main", number=444, phase="before_client"))
        self.assertEqual(data["child_fault"], dict(role="child_main", phase="before_client",
                         kind="page_missing", vector=14, access="write", target="low_page", stack="other"))
        self.assertEqual(data["main_fault"]["kind"], "general_protection_idt3")
        self.assertEqual(data["main_fault"]["vector"], 13)
        self.assertEqual(data["main_fault"]["last_stderr"], dict(level="Fatal", domain="Ipc", reason="Pipe"))
        self.assertNotIn("last_stderr", data["child_fault"])
        self.assertIsNone(parse(wire.replace("3/444/1", "1/512/0"))["missing"]["number"])
        for text in (wire + "\n" + FAULT, LOAD + wire + "\n" + WINDOW,
                     LOAD + wire + "\n" + wire + "\n", LOAD + WINDOW + wire + "\n",
                     LOAD + wire.replace("pid=2", "pid=3") + "\n" + FAULT):
            with self.assertRaises(ValueError):
                observe("", text)

    def test_explicit_exit_139_without_a_hardware_fault(self):
        wire = (ROW.replace("error=1", "error=0").replace("terminal=2", "terminal=0")
                .replace("unsupported=1", "unsupported=0").replace("children=1", "children=0")
                + " missing=- child_fault=- main_fault=-")
        data = TRIAL["observe"]("", LOAD + wire + "\n" + FAULT)["failure"]
        self.assertTrue(all(data[k] is None for k in failure.EVENTS))
        for invalid in (wire + " extra=0", wire.replace("main_fault=-", "main_fault=1/1/2/0/0/5/0/0/0"),
                        wire.replace("missing=-", "missing=1/303/1")):
            with self.assertRaises(ValueError):
                parse(invalid)

    def test_inconsistent_or_private_fields_are_not_returned(self):
        wire = ROW + EVENTS
        for a, b in (
            ("3/444/1", "3/025/1"), ("3/444/1", "1/513/1"), ("3/444/1", "1/444/2"),
            ("3/444/1", "0/444/1"), ("3/444/1", "-"), ("children=1", "children=0"),
            ("child_fault=3", "child_fault=1"), ("child_fault=3/1/4/2/1/5/0/0/0", "child_fault=-"),
            ("main_fault=1", "main_fault=2"), ("1/1/2/0/0/5", "1/1/2/3/0/5"),
            ("1/1/2/0/0/5", "1/1/9/0/0/5"), ("1/1/2/0/0/5", "1/1/2/0/0/3"),
            ("3/1/4/2/1/5", "3/1/4/2/0/5"), ("3/1/4/2/1/5", "3/1/4/0/5/5"),
            ("1/5/14", "1/5/0"), ("1/5/14", "1/20/1"), ("1/5/14", "1/1/20"),
            ("1/5/14", "1/2/private-name"), ("1/5/14", "1/2/18446744073709551615"),
            (" missing=", "  missing="), (" missing=", " note="),
        ):
            with self.assertRaises(ValueError) as err:
                parse(wire.replace(a, b))
            self.assertNotIn("private-name", str(err.exception))
        for suffix in (" missing=-", EVENTS.rsplit(" ", 1)[0], EVENTS + " more=1",
                       EVENTS + "x" * 900, EVENTS[:-3]):
            with self.assertRaises(ValueError):
                parse(ROW + suffix)

    def test_only_fixed_failure_classes_and_confirmed_phases(self):
        wire = ROW.replace("terminal=2", "terminal=3").replace("clients=0", "clients=1")
        wire += EVENTS.split(" main_fault=")[0] + " main_fault=2/3/"
        for fields, name, vector in (
            ("1/0/0/5", "invalid_opcode", 6), ("3/0/0/1", "general_protection", 13),
            ("5/3/5/5", "page_protection", 14), ("6/0/0/5", "other_exception", None),
            ("7/3/0/0", "page_denied", None), ("8/0/0/0", "unclassified_kill", None),
        ):
            data = parse(wire + fields + "/0/0/0")["main_fault"]
            self.assertEqual((data["kind"], data["vector"]), (name, vector))
            self.assertEqual((data["role"], data["phase"]), ("primary_worker", "configured"))
            self.assertNotIn("last_stderr", data)
            self.assertNotIn("49177", json.dumps(data))
        with self.assertRaises(ValueError):
            parse(wire.replace("main_fault=2/3", "main_fault=2/4") + "1/0/0/5/0/0/0")

    def test_only_first_child_history_and_closed_fatal_topic(self):
        data = TRIAL["observe"]("", LOAD + ROW + DETAILS + "\n" + FAULT)["failure"]
        first = data["child_fault"]
        self.assertEqual(first["errors"], [[4, 257, 2, 1], [3, 59, 2, 1]])
        self.assertEqual(first["files"], [[1, 1, 0], [2, 9, 2]])
        self.assertEqual(first["last_stderr"], dict(level="Fatal", domain="Other",
                                                    reason="Missing", topic="Execute"))
        self.assertEqual(data["main_fault"]["last_stderr"]["topic"], "Zygote")
        self.assertNotIn("errors", data["main_fault"])
        self.assertEqual(data["errors"], [[1, 257, 2, 3]])
        self.assertEqual(data["files"], [[1, 1, 0]])
        for i, topic in enumerate(failure.TOPICS):
            details = DETAILS.replace("1/19/1/1 ", f"1/19/1/{i} ")
            stderr = parse(ROW + details)["child_fault"]["last_stderr"]
            self.assertEqual(stderr.get("topic"), topic)
        self.assertNotIn("topic", parse(ROW + EVENTS)["main_fault"]["last_stderr"])

    def test_error_topics_cannot_be_confused_with_fatal_or_unknown_levels(self):
        def row(level, tag):
            return ROW + DETAILS.replace("main_fault=1/1/2/0/0/5/1/1/19/2",
                                         f"main_fault=1/1/2/0/0/5/{level}/19/19/{tag}")

        for code, name in failure.ERROR_TOPICS.items():
            detail = parse(row(2, code))["main_fault"]["last_stderr"]
            self.assertEqual(detail, dict(level="Error", domain="Other", reason="Other", topic=name))
            for wrong in (0, 1, 3, 4):
                with self.assertRaises(ValueError):
                    parse(row(wrong, code))
        for code in (1, 15, 16, 31, 52, 255, "0032", "private"):
            with self.assertRaises(ValueError):
                parse(row(2, code))
        self.assertEqual(parse(row(2, 0))["main_fault"]["last_stderr"],
                         dict(level="Error", domain="Other", reason="Other"))

    def test_child_rows_reject_incomplete_unrelated_or_unbounded_data(self):
        wire = ROW + DETAILS
        for before, after in [
            (" ce=", " cf="), (" ce=", " errors="), (" ce=", " ce=4/123/2/1,"),
            (" cf=", " cf=1/1/0,"), ("2/9/2", "2/9/11"), ("4/257/2", "1/257/2"),
            ("4/257/2", "2/257/2"), ("4/257/2", "4/257/0"), ("4/257/2", "4/513/2"),
            ("3/59/2/1", "3/59/2/256"), ("1/19/1/1 ", "1/19/1 "),
            ("1/19/1/1 ", "1/19/1/16 "), ("1/19/1/1 ", "2/19/1/1 "),
            ("1/19/1/1 ", "0/0/0/1 "), ("1/19/1/1 ", "1/19/1/private-49177 "),
            (" cf=", " cf=private-49177"), (" ce=", " ce=private-49177"),
        ]:
            with self.subTest(before=before, after=after):
                self.assertIn(before, wire)
                with self.assertRaises(ValueError) as err:
                    parse(wire.replace(before, after))
                self.assertNotIn("49177", str(err.exception))
        for suffix in (DETAILS.split(" cf=")[0], DETAILS.split(" ce=")[0],
                       EVENTS + " ce=- cf=-", DETAILS + " unexpected=0"):
            with self.assertRaises(ValueError):
                parse(ROW + suffix)
        no_child = ROW.replace("children=1", "children=0")
        tail = DETAILS.replace("3/1/2/0/0/5/1/19/1/1", "-")
        with self.assertRaises(ValueError):
            parse(no_child + tail)
        result = parse(no_child + tail.split(" ce=")[0] + " ce=- cf=-")
        self.assertIsNone(result["child_fault"])

    def test_maximum_size_remains_within_the_existing_record_limit(self):
        longest = failure.PREFIX + " ".join(f"{k}={failure.MASK}" for k in failure.COUNTERS)
        for key, entry, count in (("recent", "4/512/255/255", 12),
                                  ("errors", "4/512/255/255", 8), ("files", "7/9/10", 8)):
            longest += f" {key}=" + ",".join([entry] * count)
        longest += " missing=4/512/4 child_fault=4/4/5/3/5/5/4/19/19 main_fault=2/4/5/3/5/5/4/19/19"
        longest = longest.replace("/4/19/19", "/1/19/19/15")
        longest += " ce=4/512/255/255,4/512/255/255 cf=7/9/10,7/9/10"
        self.assertLessEqual(len(longest), 896)
        # Even leaving every other field at the u64 maximum, the existing
        # parser bounds these four counters much more tightly.
        for key, maximum in dict(error=1, opened=32, used=32, terminal=4).items():
            longest = longest.replace(f" {key}={failure.MASK}", f" {key}={maximum}")
        longest = longest.replace(failure.PREFIX, "usb-window-stop: ")
        longest += " mp=1 assets=65535/65535/65535/65535/851967/65535"
        self.assertLessEqual(len(longest), 896)
