import unittest

import desktop_child_report as report

JOB = {"pid": 3, "mount_ms": 70}
ROW = "usb-child-exit: pid=3 seq=1 exec=1 kept=0 code=0 signal=11 threads=2\r\n"
TOTAL = "usb-child-summary: pid=3 children=1 threads=3 overflow=0\n"


class ChildReport(unittest.TestCase):
    def test_fixed_profile_files_follow_the_archive_and_preserve_prior_masks(self):
        import desktop_origin_probes as probes
        from discord_linux.processes import PROFILE_FILES
        self.assertEqual(probes.NAMES, tuple(PROFILE_FILES))
        base = ("usb-loading: pid=2 turns=0 calls=17 timers=2 unsupported=0 children=0 clients=0"
                " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                " origin=2/3/1 waits=3/1/0/1/0/1/0/0/0/0/0/0/1 seen=9 leader=5"
                " recent=2/202/0/1,1/232/0/1 errors=1/257/2/2 files=1/3/7")
        launch = " forks=" + "/".join(["0"] * 27) + " assets=1/1/128/0/0"

        def row(masks, turn=0, tail=launch):
            probe = f" probes={masks}" if masks is not None else ""
            return base.replace("turns=0", f"turns={turn}") + probe + tail

        good = "1/69/1/4/65/0/1"
        job = dict(pid=2, mapping_ms=0)
        report.startup(row(None, tail=""), job)
        report.startup(row(good, turn=1), job)
        profile = job["startup"][-1]["activity"]["primary"]["profile_files"]
        self.assertEqual(profile["statx"], ["settings", "logs", "resource_modules"])
        self.assertEqual(profile["opened"], ["settings"])
        self.assertEqual(profile["found"], ["logs"])
        self.assertEqual(profile["missing"], ["settings", "resource_modules"])
        self.assertEqual(profile["other_error"], ["settings"])
        for invalid in ("2048/0/0/0/2048/0/0", "0/0/0/0/0/0/0/0", "1/0/0/0/0/0/0",
                        "0/1/1/0/0/0/0", "0/0/0/0/0/0/1", "0/0/0/0/0/0/secret",
                        "1/0/1/1/0/0/0", "2047/0/2047/0/0/0/0", "1/1/0/1/0/0/0"):
            with self.assertRaises(ValueError):
                report.startup(row(invalid), dict(pid=2, mapping_ms=0))
        with self.assertRaises(ValueError):
            report.startup(row(good, tail=""), dict(pid=2, mapping_ms=0))
        for invalid in (None, "1/69/1/4/65/0/0"):
            with self.assertRaises(ValueError):
                report.startup(row(invalid, turn=2), job)
        report.startup(row(good, turn=2), job)
        legacy = dict(pid=2, mapping_ms=0)
        report.startup(row(None), legacy)
        with self.assertRaises(ValueError):
            report.startup(row(good, turn=1), legacy)

    def test_primary_ipc_after_build_information_has_fixed_results_and_valid_history(self):
        base = ("usb-loading: pid=2 turns={} calls=17 timers=2 unsupported=0 children=0 clients=0"
                " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                " origin=2/3/1 waits=3/1/0/1/0/1/0/0/0/0/0/0/1 seen=9 leader={}"
                " recent=2/202/0/1,1/232/0/1 errors=1/257/2/2 files=1/3/7")

        def row(mask=84, turn=0, leader=5, opened=9, pairs=1, credentials=1, failed=False):
            fields = [pairs, credentials] + [0] * 25
            if failed:
                fields[11:13] = (53, 14)
            if mask is not None:
                fields.append(mask)
            return (base.format(turn, leader) + " forks=" + "/".join(map(str, fields))
                    + f" assets=1/{opened}/128/0/0")

        job = dict(pid=2, mapping_ms=0)
        report.startup(row(), job)
        launch = job["startup"][0]["activity"]["primary"]["process_launch"]
        self.assertEqual(launch["leader_ipc_after_build_info"],
                         ["route_unsupported", "seqpacket_created", "passcred_applied"])
        for bad in (row(opened=1), row(pairs=0), row(credentials=0), row(256), row(32),
                    row(128), row(leader=2), row("0084"), row("unknown")):
            with self.assertRaises(ValueError):
                report.startup(bad, dict(pid=2, mapping_ms=0))
        report.startup(row(255, leader=8, failed=True), dict(pid=2, mapping_ms=0))
        for bad in (row(None, turn=1), row(16, turn=1), row(85, turn=1)):
            with self.assertRaises(ValueError):
                report.startup(bad, job)
        report.startup(row(85, turn=1, leader=6), job)
        earlier = dict(pid=2, mapping_ms=0)
        report.startup(row(None), earlier)
        with self.assertRaises(ValueError):
            report.startup(row(turn=1), earlier)

    def test_primary_creator_and_repeat_exec_are_checked_separately(self):
        base = ("usb-loading: pid=2 turns=0 calls=17 timers=2 unsupported=0 children=0 clients=0"
                " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                " origin=2/3/1 waits=3/1/0/1/0/1/0/0/0/0/0/0/1 seen=9 leader=5"
                " recent=2/202/0/1,1/232/0/1 errors=1/257/2/2 files=1/3/7")
        earlier = [0, 0, 1, 0, 0, 0, 1, 0, 0, 2, 0, 0, 0, 13, 22, 0]
        more = [1, 0, 0, 3, 72, 9, 64, 17, 64, 16, 2]

        def row(extra, turn=0):
            fields = "/".join(map(str, earlier + extra))
            return base.replace("turns=0", f"turns={turn}") + f" forks={fields} assets=1/1/128/0/0"

        job = dict(pid=2, mapping_ms=0)
        report.startup(row(more), job)
        launch = job["startup"][0]["activity"]["primary"]["process_launch"]
        self.assertEqual(launch["leader_children"], 1)
        self.assertEqual(launch["other_setup_failure"], dict(number=72, errno=9))
        self.assertEqual(launch["rejected_signal_actions"], ["kill", "stop"])
        self.assertEqual(launch["after_self_link_rejected"], ["crash_reporter"])
        self.assertEqual(launch["other_rejected_roles"], ["unclassified", "crash_reporter"])
        for index, value in ((0, 2), (1, 1), (2, 1), (3, 0), (3, 32), (4, 513), (4, 59),
                             (5, 0), (6, 1), (7, 1), (8, 1), (9, 4), (10, 0)):
            changed = more.copy()
            changed[index] = value
            with self.subTest(index=index, value=value), self.assertRaises(ValueError):
                report.startup(row(changed), dict(pid=2, mapping_ms=0))
        for index, value in ((0, 0), (3, 1), (4, 73), (5, 10), (8, 0), (9, 0), (10, 14)):
            changed = more.copy()
            changed[index] = value
            with self.subTest(index=index, value=value), self.assertRaises(ValueError):
                report.startup(row(changed, 1), job)
        with self.assertRaises(ValueError):
            report.startup(row([], 1), job)
        report.startup(row(more, 1), job)

    def test_post_archive_process_launch_is_bounded_and_preserves_first_errors(self):
        base = ("usb-loading: pid=2 turns=0 calls=17 timers=2 unsupported=0 children=0 clients=0"
                " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                " origin=2/3/1 waits=3/1/0/1/0/1/0/0/0/0/0/0/1 seen=9 leader=5"
                " recent=2/202/0/1,1/232/0/1 errors=1/257/2/2 files=1/3/7")
        observed = [1, 1, 1, 1, 0, 0, 1, 2, 0, 64, 17, 56, 14, 72, 9, 2]

        def row(values, mask=9, turn=0):
            return (base.replace("turns=0", f"turns={turn}") + " forks="
                    + "/".join(map(str, values)) + f" assets=1/{mask}/128/0/0")

        job = dict(pid=2, mapping_ms=0)
        report.startup(row(observed), job)
        launch = job["startup"][0]["activity"]["primary"]["process_launch"]
        self.assertEqual(launch["children"], 1)
        self.assertEqual(launch["accepted_roles"], ["other_absolute"])
        self.assertEqual(launch["rejected_roles"], ["unclassified", "crash_reporter"])
        self.assertEqual(launch["setup_failure"], dict(number=72, errno=9))
        self.assertEqual(launch["owner_failure"], dict(number=56, errno=14))
        self.assertEqual(launch["exec_errno"], 2)
        for index, value in ((0, 256), (1, 8), (2, 0), (3, 2), (4, 2), (8, 1), (9, 0),
                             (10, 7), (11, 59), (12, 0), (13, 513), (13, 59), (14, 0), (15, 0)):
            changed = observed.copy()
            changed[index] = value
            with self.subTest(index=index, value=value), self.assertRaises(ValueError):
                report.startup(row(changed), dict(pid=2, mapping_ms=0))
        for invalid in (row(observed, 1), row(observed, 8), row(observed[:-1]),
                        row([0] * 17), row([0] * 15 + ["not-a-number"])):
            with self.assertRaises(ValueError):
                report.startup(invalid, dict(pid=2, mapping_ms=0))
        for index, value in ((0, 0), (9, 2), (10, 16), (11, 57), (14, 13), (15, 9)):
            changed = observed.copy()
            changed[index] = value
            with self.subTest(index=index, value=value), self.assertRaises(ValueError):
                report.startup(row(changed, turn=1), job)
        with self.assertRaises(ValueError):
            report.startup(base.replace("turns=0", "turns=1") + " assets=1/9/128/0/0", job)
        report.startup(row(observed, turn=1), job)
        early = dict(pid=2, mapping_ms=0)
        report.startup(base, early)
        report.startup(row([0] * 16, mask=1, turn=1), early)
        report.startup(row(observed, turn=2), early)

    def test_startup_census_is_bounded_and_attached_only_to_complete_turns(self):
        job = dict(pid=2, mapping_ms=0)
        base = ("usb-loading: pid=2 turns=0 calls=17 timers=2 unsupported=0 children=0 clients=0"
                " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3")
        suffix = (" origin=2/3/1 waits=3/1/0/1/0/1/0/0/0/0/0/0/1 seen=9 leader=5"
                  " recent=2/202/0/1,1/232/0/1 errors=1/257/2/2 files=1/3/7 assets=1/1/128/0/0")
        report.startup(base + suffix, job)
        row = job["startup"][0]["activity"]
        self.assertEqual((row["groups"], row["child_threads"], row["child_ready"]), (2, 3, 1))
        main = row["primary"]
        self.assertEqual((main["main"], main["deadline"], main["timed"]), ("epoll", True, 1))
        self.assertEqual(main["waits"]["futex"], 1)
        self.assertEqual(main["origin_assets"]["missing"], ["updater_addon"])
        self.assertEqual(main["recent"][0], [2, 202, 0, 1])
        self.assertNotIn("access", main["origin_assets"])
        reporter = dict(pid=2, mapping_ms=0)
        report.startup(base + suffix + "/4096", reporter)
        observed = reporter["startup"][0]["activity"]["primary"]["origin_assets"]
        self.assertEqual(observed["reporter_exec"], ["missing"])
        self.assertNotIn("access", observed)
        with_dirs = dict(pid=2, mapping_ms=0)
        report.startup(base + suffix.replace("assets=1/1/128/0/0", "assets=4097/36865/4224/4096/0"), with_dirs)
        obs = with_dirs["startup"][0]["activity"]["primary"]["origin_assets"]
        self.assertEqual(obs["profile_mkdir"], ["configuration", "profile", "logs"])
        self.assertEqual(obs["singleton_lock"], ["created"])
        self.assertEqual(obs["open"], ["app_archive"])
        self.assertEqual(obs["missing"], ["updater_addon"])
        with_lock = dict(pid=2, mapping_ms=0)
        report.startup(base + suffix.replace("assets=1/1/128/0/0", "assets=1/32769/57472/0/0"), with_lock)
        profile = with_lock["startup"][0]["activity"]["primary"]["origin_assets"]
        self.assertEqual(profile["singleton_lock"], ["created", "absent"])
        self.assertEqual(profile["open"], ["app_archive"])
        self.assertEqual(profile["missing"], ["updater_addon", "profile_module", "profile_addon"])
        probe = dict(pid=2, mapping_ms=0)
        report.startup(base + suffix + "/8", probe)
        assets = probe["startup"][0]["activity"]["primary"]["origin_assets"]
        self.assertEqual(assets["access"], ["build_info"])
        self.assertEqual(assets["open"], ["app_archive"])
        with self.assertRaises(ValueError):
            report.startup(base + suffix + "/0", dict(pid=2, mapping_ms=0))
        second = base.replace("turns=0", "turns=1")
        with self.assertRaises(ValueError):
            report.startup(second, job)
        report.startup(second + " origin=2/3/1 waits=-", job)
        self.assertIsNone(job["startup"][1]["activity"]["primary"])
        for old, new in [("origin=2", "origin=0"), ("2/3/1", "2/3/4"), ("2/3/1", "1/3/1"),
                         ("3/1/0/1", "0/1/0/1"), ("3/1/0/1", "13/0/0/1"),
                         ("3/1/0/1", "3/1/1"), ("0/0/1 seen", "0/0/0 seen"),
                         ("seen=9", "seen=18"), ("leader=5", "leader=10"),
                         ("errors=1", "errors=3"), ("1/3/7", "/home/private"),
                         ("1/1/128", "1/1/4096"), ("assets=", "unknown=")]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                report.startup(base + suffix.replace(old, new), dict(pid=2, mapping_ms=0))
        with self.assertRaises(ValueError):
            report.startup(base.split(" phase=")[0] + suffix, dict(pid=2, mapping_ms=0))

    def test_advice_rejections_use_only_bounded_categories_from_the_original_group(self):
        def sample(turn, calls, status):
            return (f"usb-loading: pid=2 turns={turn} calls={calls + 2} timers=0 unsupported=0 children=0 clients=0"
                    " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                    " origin=1/0/0 waits=2/1/0/0/1/0/0/0/0/0/0/0/1"
                    f" seen={calls + 2} leader={calls + 2} recent=1/28/22/1 errors=1/28/22/1 files=-"
                    f" epolls=12/1{status} assets=1/1/0/0/0")

        first = " advice=1/1/0/Anonymous/R"
        latest = " advice=3/32769/0/Anonymous/R"
        job = dict(pid=2, mapping_ms=0)
        report.startup(sample(0, 1, first), job)
        report.startup(sample(1, 3, latest), job)
        primary = job["startup"][-1]["activity"]["primary"]
        self.assertEqual(primary["rejected_advice"], dict(
            count=3, requests=["dontneed", "other"], first="dontneed",
            source="Anonymous", access="R"))
        self.assertEqual(primary["origin_assets"]["open"], ["app_archive"])
        self.assertEqual(primary["poll_epoll"], dict(checks=12, ready=1))
        for bad in ("", first, latest.replace("/R", "/Rw"), latest.replace("69/0/", "69/15/"),
                    latest.replace("=3/", "=5/"), latest.replace("=3/", "=2/"),
                    latest.replace("32769", "1"), latest.replace("32769", "32771")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                report.startup(sample(2, 4, bad), job)
        report.startup(sample(2, 4, latest), job)

        guards = dict(pid=2, mapping_ms=0)
        report.startup(sample(0, 1, " advice=1/65536/16/Anonymous/Rw"), guards)
        report.startup(sample(1, 3, " advice=3/229376/16/Anonymous/Rw"), guards)
        observed = guards["startup"][-1]["activity"]["primary"]["rejected_advice"]
        self.assertEqual(observed, dict(
            count=3, requests=["other", "guard_install", "guard_remove"],
            first="guard_install", source="Anonymous", access="Rw"))

        for bad in ("0/0/0/Anonymous/R", "1/3/0/Private/R", "1/1/1/Private/R",
                    "1/262144/18/Shared/None", "1/65536/17/Shared/None",
                    "2/1/4294967295/NoExec/None",
                    "1/1/0/Empty/R", "1/1/0/Unmapped/Rx", "1/1/0/Private/Wx",
                    "01/1/0/Private/R", "1/2/1/path/None", "6/2/1/Private/R",
                    "1/1/0/Empty/Unknown/0", "1/1/0/Empty/Unknown advice=1"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                report.startup(sample(0, 3, " advice=" + bad), dict(pid=2, mapping_ms=0))
        for shape in ("Empty", "Unaligned", "Unmapped"):
            legacy = dict(pid=2, mapping_ms=0)
            report.startup(sample(0, 1, ""), legacy)
            record = f" advice=1/32768/15/{shape}/Unknown"
            with self.assertRaises(ValueError):
                report.startup(sample(1, 1, record), legacy)
            report.startup(sample(1, 2, record), legacy)

    def test_poll_of_epoll_counts_only_scans_and_never_identifies_descriptors(self):
        sample = ("usb-loading: pid=2 turns=0 calls=1 timers=0 unsupported=0 children=0 clients=0"
                  " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                  " origin=1/0/0 waits=2/1/0/0/1/0/0/0/0/0/0/0/1 seen=1 leader=1"
                  " recent=1/7/0/1 errors=- files=-")
        for suffix in ("", " assets=1/0/0/0/0"):
            job = dict(pid=2, mapping_ms=0)
            report.startup(sample + " epolls=12/1" + suffix, job)
            primary = job["startup"][0]["activity"]["primary"]
            self.assertEqual(primary["poll_epoll"], {"checks": 12, "ready": 1})
            self.assertEqual("origin_assets" in primary, bool(suffix))
        for value in ("0/0", "1/2", "4", "4/03", "2/2/0", "1/private", "1/1 epolls=1/1",
                      "18446744073709551616/1"):
            with self.subTest(value=value), self.assertRaises(ValueError):
                report.startup(sample + " epolls=" + value, dict(pid=2, mapping_ms=0))

    def test_long_poll_replies_preserve_the_first_timeout_prefix(self):
        def sample(turn, seen, suffix):
            return (f"usb-loading: pid=2 turns={turn} calls={seen} timers=0 unsupported=0 children=0 clients=0"
                    " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                    " origin=1/0/0 waits=2/1/0/0/1/0/0/0/0/0/0/0/1"
                    f" seen={seen} leader={seen} recent=1/271/0/1 errors=- files=-"
                    f" clock={turn}/2/2/2/0/1{suffix} interests=1/1/1/0 epolls=2/1 assets=1/1/0/0/0")

        job = dict(pid=2, mapping_ms=0)
        report.startup(sample(0, 10, ""), job)
        report.startup(sample(1, 11, " resume=1/0/0/0"), job)
        report.startup(sample(2, 14, " resume=1/1/0/0/202/0/257/2"), job)
        expected = dict(ready=1, timeouts=1, interrupted=0, failed=0,
                        after_first_timeout=[[202, 0], [257, 2]])
        primary = job["startup"][-1]["activity"]["primary"]
        self.assertEqual(primary["poll_returns"], expected)
        self.assertEqual(primary["poll_interests"]["read"], ["eventfd"])
        self.assertEqual(primary["poll_epoll"], dict(checks=2, ready=1))
        self.assertEqual(primary["origin_assets"]["open"], ["app_archive"])
        for bad in ("", " resume=1/0/0/0", " resume=1/1/1/0/202/0", " resume=1/1/0/0/202/0/257/5",
                    " resume=1/1/0/0/202/0/257/2/52/0/11/0"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                report.startup(sample(4, 15, bad), job)
        report.startup(sample(4, 15, " resume=1/1/0/0/202/0/257/2/512/255"), job)
        for bad in ("0/0/0/0", "1/2/0", "1/1/0/0/5", "1/0/0/0/3/0",
                    "0/1/0/0/513/0", "0/1/0/0/1/134", "1/1/0/0/2/256",
                    "8/3/0/0", "9/1/0/0/word/0", "0/1/0/0/" + "1/0/" * 6 + "1/0"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                report.startup(sample(0, 10, " resume=" + bad), dict(pid=2, mapping_ms=0))

    def test_origin_clock_tracks_primary_and_child_deadlines_until_long_idle_turns(self):
        base = ("usb-loading: pid=2 turns={} calls=17 timers=2 unsupported=0 children=0 clients=0"
                " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                " origin=2/3/1 waits=3/1/0/1/0/1/0/0/0/0/0/0/1 seen=9 leader=5"
                " recent=2/202/0/1,1/232/0/1 errors=1/257/2/2 files=1/3/7")
        job = dict(pid=2, mapping_ms=0)
        for turn in report.ORIGIN_TURNS:
            elapsed = turn
            row = f" clock={elapsed}/{60000-elapsed}/{60000-elapsed}/0/1/2"
            report.startup(base.format(turn) + row + " epolls=3/1 assets=1/1/128/0/0", job)
        self.assertEqual(job["startup"][-1]["turns"], 32768)
        activity = job["startup"][-1]["activity"]
        self.assertEqual(activity["clock"], dict(elapsed_ms=32768, main_ms=27232,
                         primary_ms=27232, nearest_ms=0, due=1, timed=2))
        self.assertEqual(activity["primary"]["poll_epoll"], dict(checks=3, ready=1))
        self.assertEqual(activity["primary"]["origin_assets"]["missing"], ["updater_addon"])
        with self.assertRaises(ValueError):
            report.startup(base.format(65536) + row, job)
        for bad in ("0/2/3/1/0/2", "0/5/4/4/0/2", "0/5/5/4/0/1", "0/5/5/4/1/2",
                    "0/5/5/0/0/2", "0/5/5/0/3/2", "0/5/5/5/0/4", "0/0/0/0/0/0",
                    "0/0/0/0/0", "0/-1/0/0/1/1", "0/0/0/0/1/01", "0/0/0/0/1/1/1"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                report.startup(base.format(0) + " clock=" + bad, dict(pid=2, mapping_ms=0))
        first = dict(pid=2, mapping_ms=0)
        report.startup(base.format(0) + " clock=123/2/2/2/0/1", first)
        for wrong in ("", " clock=122/1/1/1/0/1"):
            with self.assertRaises(ValueError):
                report.startup(base.format(1) + wrong, first)

    def test_clock_distinguishes_an_untimed_main_thread_from_a_due_child(self):
        base = ("usb-loading: pid=2 turns=0 calls=0 timers=0 unsupported=0 children=0 clients=0"
                " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                " origin=2/1/0 waits=2/0/0/0/1/0/0/0/0/0/0/0/0 seen=0 leader=0"
                " recent=- errors=- files=- clock=32768/0/0/0/")
        for timed in (0, 1):
            job = dict(pid=2, mapping_ms=0)
            report.startup(base + f"{timed}/{timed}", job)
            clock = job["startup"][0]["activity"]["clock"]
            self.assertEqual(clock, dict(elapsed_ms=32768, main_ms=None, primary_ms=None,
                             nearest_ms=0 if timed else None, due=timed, timed=timed))

    def test_startup_service_counters_refer_to_the_family_and_are_bounded(self):
        base = ("usb-loading: pid=2 turns={} calls=30 timers=0 unsupported=4 children=0 clients=2"
                " protocol=0 commits=0 read=97 mapped=18 phase=2 free_bytes=32 free_blocks=2 used_frames=3"
                " origin=2/1/0 waits=2/1/0/0/1/0/0/0/0/0/0/0/1 seen=1 leader=1"
                " recent=1/271/0/1 errors=- files=- clock=29/650/650/650/0/1"
                " interests=3/515/515/0/0/1 assets=1/1/0/0/0")
        values = [14, 2, 1, 0, 3, 1, 2, 97, 13, 1, 97, 18, 1, 512, 0, 0]

        def row(turn, edits=()):
            nums = values.copy()
            if turn == 2:
                nums[14] = 77
            for i, value in edits:
                nums[i] = value
            return base.format(turn) + " services=" + "/".join(map(str, nums))

        job = dict(pid=2, mapping_ms=0)
        report.startup(row(0), job)
        report.startup(row(1, [(1, 1), (2, 0), (3, 1), (14, 77)]), job)
        current = job["startup"][-1]["activity"]
        self.assertEqual(current["services"], dict(
            wayland=dict(requests=14, live=1, partial=0, pending=1),
            ip=dict(streams=3, datagrams=1, connects=2, open_error=97, connect_error=13),
            archive=dict(opens=1, read=97, mapped=18), unsupported_numbers=[0, 511, 76]))
        self.assertEqual(current["primary"]["poll_interests"]["private_services"], ["wayland"])
        for i, value in [(0, 13), (1, 3), (2, 3), (3, 3), (4, 31), (4, 0), (5, 0), (6, 0),
                         (7, 4096), (8, -1), (9, 0), (10, 96), (10, 98), (11, 19), (12, 513),
                         (12, 0), (13, 1), (14, 0), (15, 1)]:
            with self.subTest(bit=i, value=value), self.assertRaises(ValueError):
                report.startup(row(2, [(i, value)]), job)
        for bad in [base.format(2), row(2) + "/1", row(2) + " services=2", row(2) + "0"*280]:
            with self.assertRaises(ValueError):
                report.startup(bad, job)
        legacy = dict(pid=2, mapping_ms=0)
        report.startup(base.format(0), legacy)
        with self.assertRaises(ValueError):
            report.startup(row(1), legacy)

    def test_startup_stderr_topics_are_fixed_cumulative_and_bound_to_primary_calls(self):
        base = ("usb-loading: pid=2 turns={} calls=30 timers=0 unsupported=0 children=0 clients=0"
                " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                " origin=1/0/0 waits=0/0/1/0/0/0/0/0/0/0/0/0/0 seen=7 leader=3"
                " recent=1/1/0/1 errors=- files=- services=0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0")
        job = dict(pid=2, mapping_ms=0)
        report.startup(base.format(0) + "/1/0/0", job)
        report.startup(base.format(1) + "/2/1/7", job)
        report.startup(base.format(2) + "/4/3/143", job)
        last = job["startup"][-1]["activity"]["services"]["stderr"]
        self.assertEqual(last, dict(writes=4, complete=3,
                         topics=["electron_main", "uncaught_exception", "syntax_error",
                                 "missing_module", "wasm_unavailable"]))
        for suffix in ("", "/1", "/4/3", "/4/3/143/0", "/4/3/private", "/4/3/65536",
                       "/3/3/143", "/4/4/143", "/4/3/15", "/4/3/159", "/5/4/191", "/8/4/143"):
            with self.subTest(suffix=suffix), self.assertRaises(ValueError):
                report.startup(base.format(4) + suffix, job)
        self.assertEqual(len(job["startup"]), 3)
        for suffix in ("/1/0/4", "/1/1/12", "/1/1/65536", "/2/3/0"):
            with self.assertRaises(ValueError):
                report.startup(base.format(0) + suffix, dict(pid=2, mapping_ms=0))
        legacy = dict(pid=2, mapping_ms=0)
        report.startup(base.format(0), legacy)
        with self.assertRaises(ValueError):
            report.startup(base.format(1) + "/0/0/0", legacy)

    def test_split_lines_are_separate_and_pending_local_replies_can_drain(self):
        base = ("usb-loading: pid=2 turns={} calls=30 timers=0 unsupported=0 children=0 clients=2"
                " protocol=0 commits=0 read=0 mapped=0 phase=2 free_bytes=32 free_blocks=2 used_frames=3"
                " origin=1/0/0 waits=0/0/1/0/0/0/0/0/0/0/0/0/0 seen=11 leader=3"
                " recent=1/1/0/1 errors=- files=- services=4/2/0/0/0/0/0/0/0/0/0/0/0/0/0/0")
        job = dict(pid=2, mapping_ms=0)
        report.startup(base.format(0) + "/2/1/4/0/0/0/2/1", job)
        report.startup(base.format(1) + f"/3/1/4/1/{1 << 18}/0/0/2", job)
        report.startup(base.format(2) + f"/5/2/{4+(1 << 29)}/1/{1 << 18}/1/0/0", job)
        services = [s["activity"]["services"] for s in job["startup"]]
        self.assertEqual(services[2]["stderr"], dict(writes=5, complete=2, topics=["syntax_error",
                         "chromium_warning"], reassembled=1, reassembled_topics=["ipc"], clipped=1))
        self.assertEqual([(s["wayland"]["unread_by_server"], s["wayland"]["unread_by_client"])
                          for s in services], [(2, 1), (0, 2), (0, 0)])
        old = f"/5/2/{4+(1 << 29)}/1/{1 << 18}/1"
        for line in (old, old + "/0", old + "/0/0/0", old + "/3/0", old + "/0/3", "/5/2/4",
                     old.replace("/1/262144", "/0/0") + "/0/0", old[:-1] + "0/0/0",
                     old.replace("262144", "262148") + "/0/0"):
            with self.subTest(line=line), self.assertRaises(ValueError):
                report.startup(base.format(4) + line, job)
        self.assertEqual(len(job["startup"]), 3)
        for line in ("/1/0/0/1/0/0/0/0", "/1/0/0/0/1/0/0/0", "/1/1/0/0/0/1/0/0",
                     "/2/0/0/1/12/0/0/0", f"/2/0/0/1/{1 << 31}/0/0/0", "/2/0/0/1/0/0/1/secret"):
            with self.subTest(line=line), self.assertRaises(ValueError):
                report.startup(base.format(0) + line, dict(pid=2, mapping_ms=0))

    def test_console_markers_are_bounded_distinct_and_primary_only(self):
        base = ("usb-loading: pid=2 turns={} calls=30 timers=0 unsupported=0 children=0 clients=0"
                " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                " origin=1/0/0 waits=0/0/1/0/0/0/0/0/0/0/0/0/0 seen=7 leader=3"
                " recent=1/1/0/1 errors=- files=- services=0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0"
                "/1/1/8/0/0/0{}/0/0/0/0/0/0/0/0/0")
        job = dict(pid=2, mapping_ms=0)
        for turn, value in [(0, "/0/0/0"), (1, "/2/2/33"), (2, "/3/2/33")]:
            report.startup(base.format(turn, value), job)
        details = job["startup"][-1]["activity"]["services"]
        self.assertEqual(details["console"], dict(writes=3, lines=2,
                         markers=["starting_app", "blackbox_prefix"]))
        self.assertEqual(details["stderr"]["topics"], ["missing_module"])
        self.assertEqual(details["wayland"]["unread_bytes"], 0)
        for value in ("", "/3", "/3/2", "/4/3/private", "/4/3/64", "/4/3/1", "/3/3/35",
                      "/2/2/33", "/4/1/33", "/4/3/39", "/7/2/33", "/4/5/33"):
            with self.subTest(value=value), self.assertRaises(ValueError):
                report.startup(base.format(4, value), job)
        self.assertEqual(len(job["startup"]), 3)
        legacy = dict(pid=2, mapping_ms=0)
        report.startup(base.format(0, ""), legacy)
        with self.assertRaises(ValueError):
            report.startup(base.format(1, "/0/0/0"), legacy)

    def test_display_replies_and_main_reader_are_distinct_and_never_contain_fds(self):
        prefix = ("usb-loading: pid=2 turns={} calls=30 timers=0 unsupported=0 children=0 clients=2"
                  " protocol=0 commits=0 read=0 mapped=0 phase=2 free_bytes=32 free_blocks=2 used_frames=3"
                  " origin=2/1/0 waits=2/1/0/0/1/0/0/0/0/0/0/0/1 seen=3 leader=1"
                  " recent=1/271/0/1 errors=- files=- interests=3/515/515/0/0/1"
                  " services=33/2/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/")
        job = dict(pid=2, mapping_ms=0)
        for turn, data in [(0, "1/32/1/1/0/0/1/0"), (1, "2/56/2/1/1/0/1/1"),
                           (2, "0/0/0/0/0/0/1/0")]:
            report.startup(prefix.format(turn) + data, job)
        rows = [x["activity"]["services"]["wayland"] for x in job["startup"]]
        self.assertEqual(rows[0], dict(requests=33, live=2, partial=0, pending=0,
                         unread_by_server=0, unread_by_client=1, unread_bytes=32,
                         unread_packets=1, unread_rights=1, unread_primary_connector=0,
                         unread_read_closed=0, main_poll_readers=1, unread_in_main_poll=0))
        self.assertEqual([q["unread_in_main_poll"] for q in rows], [0, 1, 0])
        for invalid in ("1", "1/32", "0/1/0/0/0/0/1/0", "1/1/2/0/0/0/0/0",
                        "1/10/2/507/0/0/0/0", "1/262145/1/0/1/0/1/1",
                        "1/24/1/0/2/0/1/0", "1/24/1/0/0/2/1/0", "1/24/1/0/0/0/0/1",
                        "2/48/2/0/1/0/1/0", "0/0/0/0/0/0/3/0", "1/24/1/0/0/0/1/2"):
            with self.subTest(value=invalid), self.assertRaises(ValueError):
                report.startup(prefix.format(4) + invalid, job)
        for interest in ("3/515/515/0/0/2", "3/515/3/0/0/1"):
            with self.assertRaises(ValueError):
                report.startup(prefix.format(4).replace("3/515/515/0/0/1", interest)
                               + "1/24/1/0/0/0/1/1", job)
        self.assertEqual(len(job["startup"]), 3)

    def test_unread_display_registrations_are_per_connection_and_clear_after_a_read(self):
        prefix = ("usb-loading: pid=2 turns={} calls=30 timers=0 unsupported=0 children=0 clients=2"
                  " protocol=0 commits=0 read=0 mapped=0 phase=2 free_bytes=32 free_blocks=2 used_frames=3"
                  " origin=2/1/0 waits=2/1/0/0/1/0/0/0/0/0/0/0/1 seen=3 leader=1"
                  " recent=1/271/0/1 errors=- files=- interests=3/515/515/0/0/1"
                  " services=33/2/0/0/0/0/0/0/0/0/0/0/0/0/0/0/")
        remaining = "/0/0/0/0/0/0/0/0/0/0/1/32/1/1/1/0/1/0"
        job = dict(pid=2, mapping_ms=0)
        report.startup(prefix.format(0) + "1/0/0/0/0/0/0/0/1" + remaining, job)
        report.startup(prefix.format(1) + "1/1/1/1/1/1/1/1/1" + remaining, job)
        report.startup(prefix.format(2) + "0/0/0/0/0/0/0/0/0" + "/0" * 16 + "/1/0", job)
        rows = [x["activity"]["services"]["wayland"] for x in job["startup"]]
        self.assertEqual([row["unread_installed"] for row in rows], [1, 1, 0])
        self.assertEqual([row["unread_previously_read"] for row in rows], [1, 1, 0])
        for key in ("other_poll", "epoll_read", "epoll_disabled", "epoll_latched", "epoll_rebound",
                    "ever_registered", "ever_polled"):
            self.assertEqual([row["unread_" + key] for row in rows], [0, 1, 0])
        for invalid in ("2/0/0/0/0/0/0/0/0", "0/0/1/0/0/0/1/0/0", "1/0/0/0/1/0/1/0/0",
                        "1/0/0/1/0/0/0/0/0", "1/0/0/0/0/1/0/0/0", "1/1/0/0/0/0/0/0/1",
                        "1/1/0/0/0/0/0/0", "1/0/0/0/0/0/0/0/fd", "1/0/0/0/0/0/0/1/0/0"):
            with self.subTest(value=invalid), self.assertRaises(ValueError):
                report.startup(prefix.format(4) + invalid + remaining, job)
        with self.assertRaises(ValueError):
            report.startup(prefix.format(4) + remaining[1:], job)
        with self.assertRaises(ValueError):
            report.startup(prefix.format(4) + "1/0/0/0/0/0/0/0/1" + remaining[:-1] + "1", job)
        self.assertEqual(len(job["startup"]), 3)

    def test_log_categories_require_complete_records_and_never_carry_client_text(self):
        prefix = ("usb-loading: pid=2 turns={} calls=30 timers=0 unsupported=0 children=0 clients=0"
                  " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                  " origin=1/0/0 waits=2/1/0/0/1/0/0/0/0/0/0/0/1 seen=11 leader=1"
                  " recent=1/1/0/1 errors=- files=- services=" + "0/" * 25)
        suffix = "/0" * 9
        job = dict(pid=2, mapping_ms=0)
        report.startup(prefix.format(0) + "0/" * 11 + "0" + suffix, job)
        first = "1/1/268435456/0/0/0/2/1/32"
        report.startup(prefix.format(1) + "8/256/8/" + first + suffix, job)
        last = "3/1/268435456/1/268435456/0/3/2/33"
        report.startup(prefix.format(2) + "9/260/8/" + last + suffix, job)
        details = job["startup"][-1]["activity"]["services"]
        self.assertEqual(details["stderr"]["reasons"], ["Missing", "Denied"])
        self.assertEqual(details["stderr"]["error_topics"], ["SharedObjectOpen", "NativeLibrary"])
        self.assertEqual(details["console"]["unclassified"], ["multiple_lines"])
        self.assertEqual(details["console"]["markers"], ["starting_app", "blackbox_prefix"])
        for invalid in ("9/260/0/", "9/260/9/", "9/261/8/", "1/260/8/", "9/256/8/",
                        "9/260/private/", "9/260/8/0/", "", "9/260/"):
            with self.subTest(value=invalid), self.assertRaises(ValueError):
                report.startup(prefix.format(3) + invalid + last + suffix, job)
        for invalid in ("0/256/8/", "8/256/0/", "8/256/256/", "8/1048576/8/", "524288/256/8/",
                        "8/260/8/", "9/256/8/"):
            with self.subTest(value=invalid), self.assertRaises(ValueError):
                report.startup(prefix.format(0) + invalid + first + suffix, dict(pid=2, mapping_ms=0))
        for non_error in ("0", "536870912", "1073741824", "8"):
            with self.assertRaises(ValueError):
                report.startup(prefix.format(0) + "8/256/8/" + first.replace("268435456", non_error)
                               + suffix, dict(pid=2, mapping_ms=0))
        self.assertEqual(len(job["startup"]), 3)

    def test_verified_addon_bytes_and_rx_observations_are_separate_and_monotonic(self):
        prefix = ("usb-loading: pid=2 turns={} calls=30 timers=0 unsupported=0 children=0 clients=0"
                  " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                  " origin=1/0/0 waits=2/1/0/0/1/0/0/0/0/0/0/0/1 seen=11 leader=1"
                  " recent=1/1/0/1 errors=- files=- services=0" + "/0" * 45)
        job = dict(pid=2, mapping_ms=0)
        for turn, state in zip(report.ORIGIN_TURNS, (1, 3, 7, 7)):
            report.startup(prefix.format(turn) + "/" + str(state), job)
            addon = job["startup"][-1]["activity"]["services"]["addon"]
            self.assertEqual(addon, dict(verified=state >= 3, rx_mapped=state == 7))
        for tail in ["", "/1", "/3"]:
            with self.subTest(tail=tail), self.assertRaises(ValueError):
                report.startup(prefix.format(report.ORIGIN_TURNS[4]) + tail, job)
        self.assertEqual(len(job["startup"]), 4)
        for tail in ["/0", "/2", "/4", "/5", "/6", "/8", "/7/1", "/text"]:
            with self.subTest(tail=tail), self.assertRaises(ValueError):
                report.startup(prefix.format(0) + tail, dict(pid=2, mapping_ms=0))
        control = dict(pid=2, mapping_ms=0)
        report.startup(prefix.format(0), control)
        self.assertNotIn("addon", control["startup"][0]["activity"]["services"])
        with self.assertRaises(ValueError):
            report.startup(prefix.format(1) + "/1", control)
        # Work may have completed before the first sampled turn.
        report.startup(prefix.format(0) + "/7", dict(pid=2, mapping_ms=0))

    def test_primary_poll_interests_omit_numbers_and_only_count_enabled_slots(self):
        base = ("usb-loading: pid=2 turns=0 calls=3 timers=0 unsupported=0 children=0 clients=0"
                " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3"
                " origin=1/0/0 waits=2/1/0/0/1/0/0/0/0/0/0/0/1 seen=1 leader=1"
                " recent=1/271/0/1 errors=- files=- clock=29/650/650/650/0/1 interests=")

        def parse(line):
            job = dict(pid=2, mapping_ms=0)
            report.startup(line, job)
            return job["startup"][0]["activity"]["primary"]["poll_interests"]

        self.assertEqual(parse(base + "5/151/147/2 epolls=13/0 assets=1/1/0/0/0"),
                         dict(slots=5, sources=["eventfd", "pipe_read", "pipe_write", "timerfd", "epoll"],
                              read=["eventfd", "pipe_read", "timerfd", "epoll"], write=["pipe_read"]))
        self.assertEqual(parse(base + "0/0/0/0"), dict(slots=0, sources=[], read=[], write=[]))
        self.assertEqual(parse(base + "2/8/8/0")["read"], ["socket"])
        self.assertEqual(parse(base + "2/1536/1536/0")["read"], ["unix_named", "socketpair"])
        observed = parse(base + "3/515/515/0/512/1")
        self.assertEqual(observed["read"], ["eventfd", "pipe_read", "unix_named"])
        self.assertEqual(observed["normal_read_only"], ["unix_named"])
        self.assertEqual(observed["private_services"], ["wayland"])
        self.assertEqual(parse(base + "1/512/512/0/0/2")["private_services"], ["session_bus"])
        self.assertEqual(parse(base + "2/512/512/0/0/3")["private_services"], ["wayland", "session_bus"])
        for bad in ("1/1/1/0/1/1", "1/1/0/0/1/0", "1/512/512/0/0/3", "1/512/512/0/0/4",
                    "1/512/512/0/1/0", "1/512/512/0/0/0/0", "2/1/3/0", "1/3/0/0", "2/8/8/16", "1/0/0/0", "0/1/0/0", "1/2048/0/0",
                    "0/0/-1/0", "0/0/0", "0/0/0/0/0", "2/1/0/0 interests=2/1/0/0"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                parse(base + bad)
        with self.assertRaises(ValueError):
            parse(base.replace("waits=2/1/0/0/1/0", "waits=3/1/0/0/0/1") + "1/8/8/0")

    def test_widget_distinguishes_no_payload_from_rejected_and_verified_payloads(self):
        row = "usb-widget: pid=3 verified=1\r\n"
        self.assertIsNone(report.widget("", ROW, JOB, True))
        self.assertIs(report.widget("", row, JOB, True), True)
        self.assertIs(report.widget("", row.replace("=1", "=0"), JOB, True), False)
        for before, after, job, requested in [
                ("", row, JOB, False), (row, row, JOB, True), ("", row * 2, JOB, True),
                ("", row.rstrip(), JOB, True), ("", row, {"pid": 3}, True),
                ("", row, dict(JOB, pid=9), True), ("", "extra " + row, JOB, True),
                ("", row.replace("=1", "=2"), JOB, True), ("", row, JOB, 1)]:
            with self.assertRaises(ValueError):
                report.widget(before, after, job, requested)

    def test_source_read_mode_only_matches_its_explicit_guest_receipt(self):
        plain = "usb-widget: pid=3 verified=1\n"
        file_mode = plain.rstrip() + " file_reads=1\r\n"
        self.assertTrue(report.widget("", file_mode, JOB, True, file_reads=True))
        self.assertFalse(report.widget("", file_mode.replace("verified=1", "verified=0"),
                                       JOB, True, file_reads=True))
        for line, requested, mode in [
                (plain, True, True), (file_mode, True, False), (file_mode, True, 1),
                (file_mode, False, True), (file_mode + file_mode, True, True),
                (file_mode.replace("reads=1", "reads=0"), True, True),
                (file_mode.replace("reads=1", "reads=01"), True, True)]:
            with self.assertRaises(ValueError):
                report.widget("", line, JOB, requested, file_reads=mode)

    def test_read_only_maps_need_a_distinct_matching_payload_receipt(self):
        row = "usb-widget: pid=3 verified=1 file_reads=1 file_maps=1\r\n"
        def check(line, reads=True, maps=True):
            return report.widget("", line, JOB, True, file_reads=reads, file_maps=maps)
        self.assertTrue(check(row))
        self.assertFalse(check(row.replace("verified=1", "verified=0")))
        self.assertIsNone(check(ROW))
        for line, reads, maps in [
                (row, True, False), (row, False, True), (row, True, 1), ("", False, True),
                (row * 2, True, True), (row.replace(" file_reads=1", ""), True, True),
                (row.replace(" file_maps=1", ""), True, True),
                (row.replace("maps=1", "maps=0"), True, True),
                (row.replace("maps=1", "maps=01"), True, True)]:
            with self.assertRaises(ValueError):
                check(line, reads, maps)

    def test_widget_maps_need_matching_stop_proof_and_separate_installed_from_denied(self):
        job = dict(JOB, window_stop={"error": 1}, exit=139)
        stop = "usb-window-stop: pid=3 error=1 ...\n"
        row = "usb-widget-map: pid=3 primary=23/0/0 children=1/12/17\r\n"
        done = "desktop job wayland exit=139 slices=50 pid=3 ap_ticks=0 ap_calls=0\n"
        sample = stop + row + done
        data = report.widget_maps("", sample, job, True, True)
        self.assertEqual(data["primary"], dict(installed=["read", "write", "execute"],
                                               denied=[], errors=[], executable_span=True))
        self.assertEqual(data["children"], dict(installed=["read"], denied=["execute", "other"],
                                                errors=["access", "other"], executable_span=False))
        self.assertIsNone(report.widget_maps("", stop + done, job, True, True))
        partial = sample.replace("23/0/0", "4/0/0")
        self.assertFalse(report.widget_maps("", partial, job, True, True)["primary"]["executable_span"])
        failed = sample.replace("23/0/0", "0/4/8").replace("1/12/17", "0/0/0")
        self.assertEqual(report.widget_maps("", failed, job, True, False)["primary"]["errors"], ["io"])
        for bad in ("23/0", "01/0/0", "32/0/0", "16/0/0", "0/0/1", "0/1/0", "0/16/1",
                    "0/1/32", "0/1/1/", "raw"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                report.widget_maps("", sample.replace("23/0/0", bad), job, True, True)
        for log in (sample + row, row + stop + done, stop + done + row,
                    stop + "x" + row + done, stop + row.strip() + done,
                    stop + row.replace("pid=3", "pid=4") + done, sample.replace("139", "0")):
            with self.assertRaises(ValueError):
                report.widget_maps("", log, job, True, True)
        for owner, enabled, valid in [
                (JOB, True, True), (job, False, True), (job, True, None), (job, True, False),
                (dict(job, pid=5), True, True), (dict(job, exit=1), True, True),
                (dict(job, window_stop={"error": 0}), True, True)]:
            with self.assertRaises(ValueError):
                report.widget_maps("", sample, owner, enabled, valid)
        with self.assertRaises(ValueError):
            report.widget_maps(row, row + sample, job, True, True)

    def test_verified_widget_read_shapes_are_bounded_separately_from_mappings(self):
        job = dict(JOB, window_stop={"error": 1}, exit=139)
        sample = ("usb-window-stop: pid=3 error=1 ...\n"
                  "usb-widget-map: pid=3 primary=0/0/0 children=0/0/0 reads=68/34/80/160\r\n"
                  "desktop job wayland exit=139 slices=50 pid=3 ap_ticks=0 ap_calls=0\n")
        data = report.widget_maps("", sample, job, True, True)
        self.assertEqual(data["primary"]["reads"],
                         dict(stream=["prefix_736", "body"], positioned=["prefix_64", "nonzero_offset"]))
        self.assertEqual(data["children"]["reads"],
                         dict(stream=["prefix_page_or_more", "body"], positioned=["nonzero_offset", "trailer"]))
        self.assertEqual(data["primary"]["installed"], [])
        old = sample.replace(" reads=68/34/80/160", "")
        self.assertNotIn("reads", report.widget_maps("", old, job, True, True)["primary"])
        empty = sample.replace("68/34/80/160", "0/0/0/0")
        self.assertEqual(report.widget_maps("", empty, job, True, False)["primary"]["reads"],
                         dict(stream=[], positioned=[]))
        for value in ("0/0/0", "0/0/0/0/0", "00/0/0/0", "256/0/0/0", "0/1/4/0",
                      "16/0/0/0", "0/0/0/128", "64/0/0/0", "66/0/0/0", "196/0/0/0",
                      "0/0/0/secret", "1/2/3/4 reads=0/0/0/0"):
            with self.subTest(value=value), self.assertRaises(ValueError):
                report.widget_maps("", sample.replace("68/34/80/160", value), job, True, True)
        for verified in (False, None, 1):
            with self.assertRaises(ValueError):
                report.widget_maps("", sample, job, True, verified)

    def test_explicit_browser_request_requires_its_own_launch_receipt(self):
        marker = "usb-jitless: pid=3\r\n"
        self.assertTrue(report.jitless("before\n", "before\n"+marker, JOB, True))
        self.assertFalse(report.jitless("", ROW, JOB, False))
        for before, after, job, requested in [
                ("", "", JOB, True), ("", marker, JOB, False), (marker, marker, JOB, True),
                ("", marker*2, JOB, True), ("", marker.strip(), JOB, True),
                ("", marker, dict(JOB, pid=4), True), ("", marker, {"pid": 3}, True),
                ("", "extra "+marker, JOB, True), ("", marker, JOB, 1)]:
            with self.assertRaises(ValueError):
                report.jitless(before, after, job, requested)

    def test_queue_receipt_is_not_window_evidence(self):
        marker = "usb-jitless: pid=3\n"
        admitted = {"pid": 3, "mapping_ms": 0}
        self.assertIsNone(report.jitless("", "", {}, True))
        self.assertIsNone(report.jitless("", "", {}, False))
        self.assertTrue(report.jitless("", marker, admitted, True))
        self.assertFalse(report.jitless("", "", admitted, False))
        for job, log, requested in [
                ({}, marker, True), ({}, marker, False),
                (admitted, marker, False), (admitted, "", True),
                (admitted, marker[:-1], True), (admitted, marker*2, True),
                (dict(admitted, pid=4), marker, True),
                (dict(admitted, mapping_ms=True), marker, True),
                (dict(admitted, mapping_ms=-1), marker, True),
                (dict(admitted, mapping_ms=1 << 64), marker, True)]:
            with self.subTest(job=job, log=log, requested=requested), self.assertRaises(ValueError):
                report.jitless("", log, job, requested)
        with self.assertRaises(ValueError):
            report.widget("", "usb-widget: pid=3 verified=1\n", admitted, True)

    def test_latest_protection_denial_is_tied_to_the_frozen_child_errors(self):
        line = ("usb-child-fault: pid=3 fault=3/1/2/0/0/5/1/19/1/1 ce=3/10/13/1,4/10/13/1 cf=- "
                "cp=1 recent=3/10/0/1,3/1/0/1 proc=-\r\n")
        for code, why in enumerate(report.PROTECTION):
            data = report.read("", ROW + line.replace("cp=1", f"cp={code}"), JOB)["first_fault"]
            self.assertEqual(data.get("protection"), {"error_index": 1, "reason": why} if why else None)
        for invalid in (line.replace("cp=1", "cp=01"), line.replace("cp=1", "cp=6"),
                        line.replace("/10/13/", "/9/13/"), line.replace("/13/", "/22/"),
                        line.replace("cp=1", "cp=1 cp=1")):
            with self.assertRaises(ValueError):
                report.read("", ROW + invalid, JOB)

    def test_absent_data_is_distinct_from_zero_and_delayed_totals(self):
        self.assertIsNone(report.read("", "other\n", JOB))
        zero = TOTAL.replace("children=1 threads=3", "children=0 threads=0")
        self.assertEqual(report.read("", zero, JOB)["exits"], [])
        text = zero + ROW + TOTAL + ROW.replace("seq=1", "seq=2").replace(
            "code=0 signal=11 threads=2", "code=139 signal=0 threads=4")
        result = report.read("start\n", "start\n" + text + "progress", JOB)
        self.assertEqual(len(result["summaries"]), 2)
        self.assertEqual([(r["code"], r["signal"]) for r in result["exits"]], [(0, 11), (139, 0)])

    def test_frozen_exception_needs_an_exit_not_an_application_status(self):
        line = ("usb-child-fault: pid=3 fault=3/1/2/0/0/5/1/19/1/1 ce=3/59/2/1 cf=1/1/0,2/0/2 "
                "recent=3/59/2/1,3/1/0/1 proc=1/5,2/0\r\n")
        receipt = report.read("", ROW + TOTAL + line, JOB)
        fault = receipt["first_fault"]
        self.assertEqual(fault["vector"], 13)
        self.assertEqual(fault["proc"], [[1, "status"], [2, None]])
        self.assertEqual(fault["recent"], [[3, 59, 2, 1], [3, 1, 0, 1]])
        self.assertNotIn("first_fault", report.read("", ROW, JOB))
        for invalid in (line, ROW + line + line, ROW + line.rstrip(),
                        ROW.replace("signal=11", "signal=0") + line,
                        ROW + line.replace("pid=3", "pid=9"),
                        ROW + line.replace("proc=1/5", "proc=2/5"),
                        ROW + line.replace("ce=3", "ce=1"),
                        ROW + line.replace("fault=3", "fault=1"),
                        ROW + line.replace("recent=", "data=private recent="),
                        ROW + line.replace("fault=3/1/2/0/0/5/1/19/1/1", "fault=-")):
            with self.assertRaises(ValueError):
                report.read("", invalid, JOB)

    def test_invalid_format_owner_and_counter_sequences(self):
        for value in [ROW + ROW, ROW.strip(), "x" + ROW, ROW + TOTAL + TOTAL, TOTAL,
                      ROW.replace("code=0", "code=139"), ROW.replace("signal=11", "signal=65"),
                      ROW.replace("exec=1", "exec=2"), ROW.replace("seq=1", "seq=01"),
                      ROW.replace("seq=1", "seq=2"), ROW.replace("pid=3", "pid=9"),
                      ROW.replace("kept=0", "kept=2"), ROW.replace("pid=3", "pid=3 text=x"),
                      ROW.replace("threads=2", "threads=4294967296"),
                      ROW + TOTAL.replace("overflow=0", "overflow=1"),
                      ROW + TOTAL.replace("threads=3", "threads=1")]:
            with self.assertRaises(ValueError):
                report.read("", value, JOB)
        for before, after, owner in ((ROW, ROW, JOB), ("abc", ROW, JOB), ("", ROW, {"pid": 3})):
            with self.assertRaises(ValueError):
                report.read(before, after, owner)

    def test_first_32_and_explicit_overflow(self):
        full = "".join(ROW.replace("seq=1", f"seq={i}") for i in range(1, 33))
        overflow = TOTAL.replace("children=1", "children=33").replace("overflow=0", "overflow=1")
        data = report.read("", full + overflow, JOB)
        self.assertEqual(len(data["exits"]), 32)
        self.assertEqual(data["summaries"][0]["children"], 33)
        for invalid in (full + ROW.replace("seq=1", "seq=33"), full + overflow.replace("overflow=1", "overflow=0"),
                        full + "".join(overflow.replace("threads=3", f"threads={i+3}") for i in range(17))):
            with self.assertRaises(ValueError):
                report.read("", invalid, JOB)
