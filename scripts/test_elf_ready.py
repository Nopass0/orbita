"""Prepared ELF profile format, validation and timing with synthetic packages."""
import gzip
from hashlib import sha256
import io
import lzma
from pathlib import Path
import runpy
import tarfile
import unittest

ROOT = Path(__file__).resolve().parent
ready = runpy.run_path(str(ROOT / "elf_ready.py"))


def bundle(entries):
    target = io.BytesIO()
    with tarfile.open(fileobj=target, mode="w:gz") as stream:
        for name, data in entries:
            member = tarfile.TarInfo(name)
            member.size = len(data)
            stream.addfile(member, io.BytesIO(data))
    return target.getvalue()


def deb(data):
    def member(name, body):
        return (f"{name:<16}{'':32}{len(body):<10}`\n".encode("ascii")
                + body + (b"\n" if len(body) % 2 else b""))
    return (b"!<arch>\n" + member("debian-binary", b"2.0\n")
            + member("control.tar.gz", b"skip this")
            + member("data.tar.xz", lzma.compress(data)))


class Prepared(unittest.TestCase):
    def test_output_depends_on_catalog_order_and_authenticated_bodies_only(self):
        a = b"a" * 512
        b = b"b" * ready["CHUNK"]
        data = [("telegram", lzma.compress(a), "file.tar.xz"), ("deb", deb(b), "file.deb")]
        packages = [(name, len(raw), sha256(raw).hexdigest(), url) for name, raw, url in data]
        entries = [(f"archives/{name}", raw) for name, raw, _ in data]
        source = bundle([("test.args", b"outside"), *reversed(entries)])
        header, body = ready["prepare"](io.BytesIO(source), packages)
        self.assertEqual(header[:8], b"ORBRDY01")
        self.assertEqual(body, a+b)
        self.assertEqual(header[48:80], sha256(body[:ready["CHUNK"]]).digest())
        self.assertEqual(header[80:], sha256(body[ready["CHUNK"]:]).digest())
        pin = f"{len(body)} {sha256(header).hexdigest()}"
        stream = io.BytesIO()
        ready["write_image"](io.BytesIO(bundle(entries)), stream, packages, pin)
        self.assertEqual(stream.getvalue(), header + body)
        for invalid in [bundle(entries[:1]), bundle(entries * 2),
                        bundle([*entries, ("autorun", b"x")]),
                        bundle([(entries[0][0], bytes(len(entries[0][1]))), entries[1]])]:
            with self.assertRaises(ValueError):
                ready["prepare"](io.BytesIO(invalid), packages)
        stream = io.BytesIO()
        with self.assertRaises(ValueError):
            ready["write_image"](io.BytesIO(source), stream, packages, "stale pin")
        self.assertEqual(stream.getvalue(), b"")

    def test_no_other_debian_member_is_a_tar_input(self):
        for invalid in (b"", b"!<arch>\n", deb(b"")[:-9],
                        deb(b"x").replace(b"data.tar.xz", b"postinst.sh")):
            with self.assertRaises(ValueError):
                ready["deb_data"](invalid)
        with self.assertRaises(ValueError):
            ready["append_tar"](bytearray(), gzip.compress(b"unaligned"), "data.tar.gz")

    def test_measure_the_prepared_mount_only_in_its_desktop_profile(self):
        costs = runpy.run_path(str(ROOT / "qemu-elf.py"))["guest_timings"]
        msg = "[app] elf: ready profile=telegram count=67 bytes=354961776 mount_us=82311\r\n"
        self.assertEqual(costs("telegram-desktop", msg), dict(
            profile="telegram", prepared=True, count=67, bytes=354961776, mount_us=82311))
        for bad in (msg+msg, msg.replace("count=67", "count=66"), msg.replace("1776", "1777"),
                    msg + "[app] elf: packages count=0", msg + "[app] elf: browser engine=x"):
            with self.assertRaises(ValueError):
                costs("telegram-desktop", bad)
        with self.assertRaises(ValueError):
            costs("telegram-window", msg)

    def test_relaunch_proves_independent_processes_with_a_single_cold_verification(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        measure = module["relaunch_measurements"]
        log = "desktop: launcher requested telegram\n" + "\n".join(module["NATIVE_CHECKS"][1:])
        log = log.replace("pid=", "pid=9").replace("profile=telegram ", "profile=telegram files=1019 mount_ms=123")
        log += ("\nlinux: Telegram first elapsed_ms=1390 calls=1579 timers=20 enosys=0 "
                "clients=2 protocol_errors=0 frames=1 releases=0 notices=0 last=none\n"
                "linux: Telegram stop elapsed_ms=5200 calls=8945 timers=50 enosys=0 "
                "clients=2 protocol_errors=0 frames=22 releases=4 notices=0 last=none\n"
                "desktop job telegram exit=0 slices=320 pid=9\n")
        totals = "linux: Telegram verification blocks=1354 main=515 offloaded=839 workers=3\n"
        cold = ("UEFI entry reached\n" + module["NATIVE_CHECKS"][0] + "\n" + totals
                + "linux: Telegram verified 100%\n" + log.replace("pid=9", "pid=8")
                .replace("mount_ms=123", "mount_ms=305").replace("elapsed_ms=1390", "elapsed_ms=1620"))
        prefix = "linux: Telegram read verification prefix=181 blocks=1354\n"
        early = cold.replace(totals, prefix + totals)
        collect = module["native_measurements"]
        self.assertEqual(collect(early, True, True)["verification"]["during_read"], 181)
        shared = prefix.rstrip().replace("prefix=181", "prefix=1353") + " main=514\n"
        check = collect(early.replace(prefix, shared), True, True)["verification"]
        self.assertEqual((check["during_read"], check["main_during_read"]), (1353, 514))
        for bad in ("main=0", "main=513", "main=515", "main=516", "main=-1", "main=1 main=2"):
            with self.assertRaises(ValueError):
                collect(early.replace(prefix, shared.replace("main=514", bad)), True, True)
        with self.assertRaises(ValueError):
            collect(early.replace(prefix, shared.replace("prefix=1353", "prefix=513")), True, True)
        first_turns = "linux: Telegram leader first turns=12\n"
        last_turns = "linux: Telegram leader stop turns=12\n"
        leader = cold.replace("linux: Telegram stop elapsed", first_turns + "linux: Telegram stop elapsed")
        leader = leader.replace("desktop job telegram exit=", last_turns + "desktop job telegram exit=")
        report = collect(leader, True, True)
        self.assertEqual((report["leader_turns"], report["stop"]["leader_turns"]), (12, 12))
        self.assertNotIn("leader_turns", collect(cold, True, True))
        self.assertNotIn("batch_handoffs", report)
        self.assertNotIn("batch_turns", report)
        variant = leader.replace("turns=12", "turns=12 batches=6 limit=128 batch_turns=6")
        for extra in (0, 1, 6):
            result = collect(variant.replace("batch_turns=6", f"batch_turns={extra}"), True, True)
            self.assertEqual((result["batch_turns"], result["stop"]["batch_turns"]), (extra, extra))
        for bad in (variant.replace("turns=12", "turns=11"),
                    variant.replace("batches=6", "batches=5"),
                    variant.replace("limit=128", "limit=256"),
                    variant.replace(" limit=128", ""),
                    variant.replace(" batch_turns=6", "", 1),
                    variant.replace("batch_turns=6", "batch_turns=5", 1),
                    variant.replace("batch_turns=6", "batch_turns=6 batch_turns=0")):
            with self.assertRaises(ValueError):
                collect(bad, True, True)
        for count in (0, 1, 24):
            marked = leader.replace("turns=12", f"turns=12 batches={count}")
            with self.subTest(count=count):
                measured = collect(marked, True, True)
                self.assertEqual((measured["batch_handoffs"], measured["stop"]["batch_handoffs"]),
                                 (count, count))
        extended = (leader.replace("turns=12", "turns=12 batches=256 limit=256")
                    .replace("calls=1579", "calls=20000").replace("calls=8945", "calls=24000"))
        sample = collect(extended, True, True)
        self.assertEqual((sample["batch_limit"], sample["stop"]["batch_limit"]), (256, 256))
        for bad in (extended.replace(" limit=256", ""), extended.replace("limit=256", "limit=512"),
                    extended.replace("batches=256", "batches=257"),
                    extended.replace("calls=20000", "calls=16639"),
                    extended.replace("batches=256", "batches=8").replace("limit=256", "limit=128", 1),
                    leader.replace("turns=12", "turns=12 batches=1", 1),
                    marked.replace("batches=24", "batches=23", 1),
                    marked.replace("batches=24", "batches=25"),
                    marked.replace("batches=24", "batches=0 batches=1"),
                    marked.replace("batches=24", "batches=-1"),
                    marked.replace("batches=24", "batches=129").replace("calls=", "calls=80")):
            with self.assertRaises(ValueError):
                collect(bad, True, True)
        for bad in (leader.replace(last_turns, "") + last_turns,
                    leader.replace(first_turns, ""), leader.replace(last_turns, ""),
                    leader + last_turns, leader + first_turns, first_turns + leader.replace(first_turns, ""),
                    leader.replace("turns=12", "turns=21"), leader.replace("turns=12", "turns=?"),
                    leader.replace("turns=12", "turns=11", 1),
                    leader.replace("turns=12", "turns=513").replace("timers=", "timers=100")):
            with self.assertRaises(ValueError):
                collect(bad, True, True)
        for bad in (early.replace("prefix=181", "prefix=840"), early.replace("prefix=181", "prefix=0"),
                    early.replace("blocks=1354", "blocks=1353", 1), early.replace(totals, ""),
                    early.replace(prefix, prefix * 2), cold + prefix):
            with self.assertRaises(ValueError):
                collect(bad, True, True)
        dma = "linux: Telegram DMA verification prefix=513\n"
        for end in ("", totals):
            sample = cold.replace(totals, dma + end)
            self.assertEqual(collect(sample, True, True)["dma_verified_blocks"], 513)
        for marker in (dma * 2, dma + prefix, dma.replace("513", "0"),
                       dma.replace("513", "516"), dma.replace("513", "?")):
            with self.assertRaises(ValueError):
                collect(cold.replace(totals, marker + totals), True, True)
        with self.assertRaises(ValueError):
            collect(cold + dma, True, True)
        pair = measure(cold, log)
        self.assertEqual((pair["first_pid"], pair["second_pid"]), (8, 9))
        warm = log.replace("desktop: launcher requested telegram\ndesktop: load telegram pid=9",
                           "TG1 request\nTG1 pid=9 1 0")
        initial = ("UEFI entry reached\nTG1 request\nTG1 pid=8 3 0\n" + module["NATIVE_CHECKS"][0]
                   + "\n" + totals + "linux: Telegram verified 100%\n"
                   + warm.split("\n", 2)[2].replace("pid=9", "pid=8"))
        compact = measure(initial, warm)
        self.assertEqual((compact["first_pid"], compact["second_pid"]), (8, 9))
        self.assertEqual(compact["guest_timings"]["mapping_ms"], 1)
        self.assertEqual((pair["mount_saved_ms"], pair["first_frame_saved_ms"]), (182, 230))
        self.assertEqual(module["native_measurements"](cold, True, True)["verification"]["offloaded"], 839)
        ready = "linux: Telegram idle blocks=62 mode=single\n"
        for marker in (ready, "linux: Telegram idle claimed=640 mode=parallel\n",
                       "linux: Telegram prepared in dock\n", "linux: Telegram left standby\n"):
            with self.assertRaises(ValueError):
                measure(cold + marker, log)
            with self.assertRaises(ValueError):
                measure(cold, log + marker)
        admitted = "desktop: admitted telegram pid=8 request_ns=2300 input_ns=30001\r\n"
        def collect(extra):
            return module["native_measurements"](cold + extra, True, True)
        self.assertEqual(collect(admitted)["admission_ns"], dict(request=2300, input=30001))
        self.assertIsNone(collect(admitted.replace("30001", "0"))["admission_ns"]["input"])
        for bad in (admitted * 2, admitted.replace("pid=8", "pid=1"), admitted.replace("30001", "7"),
                    admitted.replace("2300", "0"), admitted.replace("2300", "n")):
            with self.assertRaises(ValueError):
                collect(bad)
        for bad in (cold.replace("UEFI entry reached", ""), cold.replace("100%", "75%"),
                    cold + totals, cold.replace("main=515", "main=516"),
                    cold.replace("workers=3", "workers=0"), cold.replace("workers=3", "workers=x")):
            with self.assertRaises(ValueError):
                measure(bad, log)
        for bad in ("", cold, log + log, log + module["NATIVE_CHECKS"][0],
                    log + "linux: Telegram verified 25%", log + "UEFI entry reached", log + totals,
                    log.replace("pid=9", "pid=8"), log.replace("pid=9", "pid=1", 1),
                    log.replace("320 pid=9", "320 pid=7"), log.replace("files=1019", "files=1100"),
                    log.replace("exit=0", "exit=1"), log.replace("network=offline", "network=tcp")):
            with self.assertRaises(ValueError):
                measure(cold, bad)

    def test_vector_mode_is_a_single_consistent_boot_decision(self):
        parse = runpy.run_path(str(ROOT / "elf_telegram.py"))["vector_state"]
        line = "Orbita OS: user vector state "
        launch = "desktop: launcher requested telegram\n"
        self.assertIsNone(parse(launch))
        for avx, avx2 in ((True, True), (True, False), (False, False)):
            bits = "7" if avx else "off"
            mode = line + f"avx={str(avx).lower()} avx2={str(avx2).lower()} xcr0={bits}\r\n"
            self.assertEqual(parse(mode + launch), dict(avx=avx, avx2=avx2, xcr0=7 if avx else 0))
            for bad in (mode + mode, launch + mode, "extra " + mode, mode.strip() + "bad"):
                with self.assertRaises(ValueError):
                    parse(bad)
        for bad in ("avx=false avx2=true xcr0=off", "avx=true avx2=false xcr0=off",
                    "avx=false avx2=false xcr0=7", "avx=true avx2=true xcr0=3"):
            with self.assertRaises(ValueError):
                parse(line + bad)

    def test_admission_parts_partition_one_request_before_application_io(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        parse = module["admission_timings"]
        request = "desktop: launcher requested telegram\r\n"
        load = "desktop: load telegram pid=8 mapping+image=0ms sdk_pages=0\r\n"
        stamp = "desktop: admitted telegram pid=8 request_ns=2300 input_ns=30001\r\n"
        parts = ("desktop: admission telegram pid=8 ns identity=10 request_log=600 session=100 "
                 "root=300 job=150 load_log=1092 publish=48 grant_log=0\r\n")
        read = "linux: Telegram progress visible\r\nlinux: Telegram package read path=/pkg/telegram.ready\r\n"
        log = request + load + stamp + parts + read
        tail = "\n".join(module["NATIVE_CHECKS"][2:]).replace("pid=", "pid=8")
        tail = tail.replace("profile=telegram ", "profile=telegram files=1019 mount_ms=305")
        full = (log + "linux: Telegram desktop table pinned\n" + tail +
                "\nlinux: Telegram first elapsed_ms=1390 calls=1579 timers=20 enosys=0 "
                "clients=2 protocol_errors=0 frames=1 releases=0 notices=0 last=none\n")
        report = module["native_measurements"](full, False, launcher=True)
        expected = dict(identity=10, request_log=600, session=100, root=300,
                        job=150, load_log=1092, publish=48, grant_log=0)
        self.assertEqual(report["admission_parts_ns"], expected)
        self.assertNotIn("serial_mode", report)
        self.assertNotIn("vectors", report)
        header = "Orbita OS: COM1 tx_batch="
        for size, mode in ((1, "byte"), (16, "kvm-out"), (16, "rep")):
            stamp_uart = f"{header}{size} tx_mode={mode}\r\n"
            sample = module["native_measurements"](stamp_uart + full, False, launcher=True)
            self.assertEqual(sample["serial_mode"], mode)
            self.assertEqual(sample["admission_parts_ns"], expected)
        detect = module["serial_mode"]
        self.assertIsNone(detect(header + "16\r\n" + full))
        for batch in ("0", "16 tx_mode=byte", "1 tx_mode=kvm-out", "1 tx_mode=rep",
                      "16 tx_mode=unknown", "16 tx_mode=rep tx_mode=rep"):
            with self.assertRaises(ValueError):
                detect(header + batch + "\n" + full)
        for invalid in (full + stamp_uart, stamp_uart * 2 + full):
            with self.assertRaises(ValueError):
                detect(invalid)
        self.assertEqual(report["admission_ns"], dict(request=2300, input=30001))
        self.assertEqual(parse(log.replace("30001", "0"), True, False)["admission_parts_ns"], expected)
        self.assertNotIn("admission_parts_ns", parse(log.replace(parts, ""), True, False))
        self.assertEqual(parse(request + load + read, True, False), {})
        online = log.replace("publish=48 grant_log=0", "publish=8 grant_log=40")
        self.assertEqual(parse(online, True, True)["admission_parts_ns"]["grant_log"], 40)
        for bad in (online, log.replace(stamp, ""), log.replace(parts, parts * 2),
                    log.replace(parts, parts.replace("pid=8", "pid=9")),
                    log.replace("root=300", "root=299"), log.replace("root=300", "root=301"),
                    log.replace("request_ns=2300", "request_ns=30001"),
                    log.replace("job=150", "job=-150"), log.replace("load_log=1092", "load_log=?"),
                    log.replace(" grant_log=0", ""), log.replace(" grant_log=0", " grant_log=0 extra=0"),
                    request + stamp + load + parts, request + load + parts + stamp,
                    request + load + stamp + read + parts, request + load + stamp + read.splitlines(True)[1] + parts,
                    request + load + stamp + "linux: verified profile=telegram files=1\n" + parts):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                parse(bad, True, False)

    def test_compact_launch_keeps_all_timing_boundaries_and_records_actual_wire_checks(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        parse = module["admission_timings"]
        launch = "TG1 request\r\nTG1 pid=8 0 0\r\n"
        times = "TG1 ns 8 2300 30001 10 600 100 300 150 1092 48 0\r\n"
        report = parse(launch + times, True, False)
        self.assertEqual(report["admission_ns"], dict(request=2300, input=30001))
        self.assertEqual(report["admission_parts_ns"], dict(
            identity=10, request_log=600, session=100, root=300, job=150,
            load_log=1092, publish=48, grant_log=0))
        self.assertEqual(parse(launch, True, False), dict(admission_format="TG1", mapping_ms=0, sdk_pages=0))
        maximum = launch.replace("8 0 0", "4294967295 18446744073709551615 0")
        self.assertEqual(parse(maximum, True, False)["mapping_ms"], 2**64 - 1)
        online = launch + "TG1 TCP once\r\n" + times.replace("48 0", "8 40")
        self.assertEqual(parse(online, True, True)["admission_parts_ns"]["grant_log"], 40)
        self.assertIsNone(parse(launch + times.replace("30001", "0"), True, False)["admission_ns"]["input"])
        self.assertEqual(len(launch), 28)
        native = module["native_checks"](compact=True)
        self.assertEqual(native[1], "TG1 pid=")
        self.assertEqual(module["native_checks"]()[1], "desktop: load telegram pid=")
        tail = "\n".join(native[2:]).replace("pid=", "pid=8")
        tail = tail.replace("profile=telegram ", "profile=telegram files=1019 mount_ms=305")
        rest = (native[0] + "\n" + tail + "\nlinux: Telegram first elapsed_ms=1390 calls=1579 "
                "timers=20 enosys=0 clients=2 protocol_errors=0 frames=1 releases=0 notices=0 last=none\n")
        for suffix in ("", times):
            log = launch + suffix + rest
            full = module["native_measurements"](log, False, launcher=True)
            self.assertEqual(full["admission_format"], "TG1")
            self.assertEqual("admission_parts_ns" in full, bool(suffix))
            self.assertEqual(full["sdk_pages"], 0)
        with self.assertRaises(ValueError):
            parse(launch + times, False, False)
        with self.assertRaises(ValueError):
            parse(launch + times, True, True)
        with self.assertRaises(ValueError):
            parse(online, True, False)

    def test_compact_launch_rejects_reordered_mixed_truncated_and_invalid_records(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        parse = module["admission_timings"]
        request, load = "TG1 request\n", "TG1 pid=8 0 0\n"
        times = "TG1 ns 8 2300 30001 10 600 100 300 150 1092 48 0\n"
        log = request + load + times
        for bad in (request, load, times, request + times, load + request + times, log * 2,
                    request + log, log + times, "junk " + log, log + "TG1 unknown\n",
                    log.replace("pid=8", "pid=0"), log.replace("pid=8", "pid=4294967296"),
                    log.replace("pid=8 0", "pid=8 18446744073709551616"),
                    log.replace("pid=8 0 0", "pid=8 0 1"), log.replace("ns 8", "ns 3"),
                    log.replace("2300", "2299"), log.replace("30001", "2299"),
                    log.replace("1092", "-1"), log.replace("48 0", "47 1"),
                    log.replace("48 0", "48"), log.replace("48 0", "48 0 0"),
                    log + "desktop: admitted telegram pid=8 request_ns=2300 input_ns=30001\n",
                    "desktop: launcher requested telegram\n" + log,
                    log + "desktop: load telegram pid=8\n",
                    request + load + "linux: Telegram package read path=x\n" + times):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                parse(bad, True, False)
        for name, marker in (("serial_mode", "Orbita OS: COM1 tx_batch=16 tx_mode=rep\n"),
                             ("vector_state", "Orbita OS: user vector state avx=false avx2=false xcr0=off\n")):
            with self.assertRaises(ValueError):
                module[name](log + marker)

    def test_scheduler_stops_are_bounded_ordered_and_distinct_from_local_replies(self):
        parse = runpy.run_path(str(ROOT / "elf_telegram.py"))["scheduled"]
        prefix = "linux: Telegram scheduled first local=5 top="
        top = [(202, 7), (0, 3), (9, 3)] + [(0, 0)] * 5
        row = prefix + repr(top)
        result = parse(row, "first", 18)
        self.assertEqual((result["local"], result["stops"]), (5, 13))
        self.assertEqual(result["top"][1], {"number": 0, "count": 3})
        self.assertIsNone(parse(row, "stop", 18))
        for bad in (row + "\\n" + row, row[:-1], row.replace("local=5", "local=6"),
                    row.replace("202", "512"), row.replace("(9, 3)", "(0, 3)"),
                    row.replace("(9, 3)", "(9, 4)"), row.replace("(0, 0)", "(4, 0)"),
                    prefix + repr(top[1:]), prefix + repr([top[0], top[2], top[1], *top[3:]])):
            with self.assertRaises(ValueError):
                parse(bad, "first", 18)

    def test_screen_submission_is_separate_from_host_visibility_and_strictly_ordered(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        parse = module["frame_submission"]
        first = "linux: Telegram first elapsed_ms=12\n"
        stop = "linux: Telegram stop elapsed_ms=42\n"
        row = "linux: Telegram submit ns to_surface=610 wait_scene=9 scene=8 total=627\r\n"
        admit = dict(request=600)
        self.assertIsNone(parse(first + stop, 0, admit))
        self.assertEqual(parse(first + row + stop, 0, admit),
                         dict(to_surface=610, wait_scene=9, scene=8, total=627))
        for bad, boundary in (
                (first + row, None), (row + first, admit), (first + stop + row, admit),
                (first + row + row, admit), (first + row, dict(request=611)),
                (first + row.rstrip() + " extra=0", admit),
                (first + row.replace("ns", "ms"), admit),
                (first + row.replace("=610", "=0610"), admit),
                (first + row.replace("total=627", "total=626"), admit),
                (first + row.replace("=9", "=0").replace("627", "618"), admit),
                (first + row.replace("610", str(2**64 - 17)).replace("627", str(2**64)), admit)):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                parse(bad, 0, boundary)

    def test_first_frame_profile_reconciles_runtime_dispatch_and_timer_samples(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        collect = module["native_measurements"]
        log = "\n".join(module["NATIVE_CHECKS"]).replace(
            "verified profile=telegram ", "verified profile=telegram files=1019 mount_ms=305") + "\n"
        launch = ("linux: Telegram launch us=1110 turns=5 outside=60 enter=10 inside=1000 "
                  "leave=40 max_gap=30\r\n")
        first = ("linux: Telegram first elapsed_ms=1390 calls=1579 timers=20 enosys=0 "
                 "clients=2 protocol_errors=0 frames=1 releases=0 notices=0 last=none\r\n")
        times = ("linux: Telegram runtime us first enter=800 dispatch=100 service=50 "
                 "rotate_timer=30 rotate_syscall=15 parked=5 local_reply=95\r\n")
        top = [(511, 60), (0, 20), (9, 20)] + [(0, 0)] * 5
        ranking = f"linux: Telegram dispatch us first top={top}\r\n"
        samples = ("linux: Telegram timer samples first client=11 linker=1 libc=2 "
                   "qt=0 text=3 wayland=1 other=2\r\n")
        report = log + launch + first + times + ranking + samples
        self.assertNotIn("runtime_us", collect(log + first, False))
        self.assertNotIn("runtime_us", collect(log + launch + first, False))
        # Enter already contains local replies. The six disjoint parts fit exactly.
        self.assertEqual(collect(report, False)["runtime_us"], dict(
            enter=800, dispatch=100, service=50, rotate_timer=30, rotate_syscall=15,
            parked=5, local_reply=95,
            top=[dict(number=511, us=60), dict(number=0, us=20), dict(number=9, us=20)],
            timer_samples=dict(client=11, linker=1, libc=2, qt=0, text=3, wayland=1, other=2)))
        # The top eight need not account for every microsecond of dispatch.
        full = [(nr, 10) for nr in range(8)]
        measured = collect(report.replace(repr(top), repr(full)).replace("\r\n", "\n"), False)
        self.assertEqual(len(measured["runtime_us"]["top"]), 8)
        for line in (launch, times, ranking, samples):
            for replacement in ("", line * 2, line[:-5] + "\n"):
                with self.subTest(line=line, replacement=replacement), self.assertRaises(ValueError):
                    collect(report.replace(line, replacement), False)
        for old, new in ((first + times, times + first), (times + ranking, ranking + times),
                         ("us first", "us stop"), ("parked=5", "parked=6"),
                         ("local_reply=95", "local_reply=801"), ("service=50", "service=-1"),
                         ("libc=2", "libc=1"), ("other=2", "other=3"),
                         ("qt=0", "qt=0 extra=1"), ("top=", "top= "),
                         ("(511, 60)", "(511, 61)"), ("(511, 60)", "(512, 60)"),
                         ("(9, 20)", "(0, 20)"), ("(0, 0)", "(4, 0)")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                collect(report.replace(old, new), False)
        for bad in (top[:-1], top + [(0, 0)], top[::-1], [top[0], top[2], top[1], *top[3:]]):
            with self.subTest(top=bad), self.assertRaises(ValueError):
                collect(report.replace(repr(top), repr(bad)), False)

    def test_enter_breakdown_requires_matching_timers_replies_and_complete_roles(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        read = module["enter_profile"]
        prefix = "linux: Telegram timer samples first client=4\r\n"
        rows = []
        for reason in ("timer", "syscall"):
            for role in ("main", "worker", "child"):
                timer = reason == "timer"
                zero = int(timer and role != "child")
                partial = int(not timer and role == "child")
                full = int(timer and role == "main")
                rows.append(f"linux: Telegram enter first {reason} {role} zero={zero} "
                            f"zero_us={zero * 10} partial={partial} partial_us={partial * 8} "
                            f"full={full} full_us={full * 20} local={full * 64 + partial * 5} "
                            f"compared={full} same={full}\r\n")
        report = prefix + "".join(rows)
        counts = dict(local=69, stops=1)
        runtime = dict(enter=48)
        self.assertIsNone(read(prefix, 3, counts, runtime))
        parsed = read(report, 3, counts, runtime)
        self.assertEqual(parsed["timer"]["main"]["same"], 1)
        self.assertEqual(parsed["syscall"]["child"]["partial_us"], 8)
        for bad in (report[:-len(rows[-1])], report + rows[0], "".join(rows) + prefix,
                    prefix + "".join(rows[::-1]), report.replace("timer main", "timer worker"),
                    report.replace("local=5", "local=64"), report.replace("local=64", "local=63"),
                    report.replace("zero_us=0", "zero_us=1"), report.replace("same=1", "same=2"),
                    report.replace("compared=0", "compared=1"), report.replace("zero=1", "zero=01"),
                    report.replace("partial=1", "partial=18446744073709551616"),
                    report.replace("full=0", "full=0 pc=128")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                read(bad, 3, counts, runtime)
        for timers, stops, times in ((2, counts, runtime), (3, None, runtime),
                                     (3, dict(counts, stops=0), runtime),
                                     (3, dict(counts, local=68), runtime),
                                     (3, counts, None), (3, counts, dict(enter=49))):
            with self.assertRaises(ValueError):
                read(report, timers, stops, times)

    def test_wayland_phases_partition_entries_replies_and_timer_samples(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        collect = module["native_measurements"]
        log = "\n".join(module["NATIVE_CHECKS"]).replace(
            "verified profile=telegram ", "verified profile=telegram files=1019 mount_ms=305") + "\n"
        top = [(1, 4)] + [(0, 0)] * 7
        log += ("linux: Telegram launch us=75 turns=1 outside=2 enter=2 inside=70 leave=1 max_gap=2\n"
                "linux: Telegram first elapsed_ms=1390 calls=73 timers=4 enosys=0 "
                "clients=2 protocol_errors=0 frames=1 releases=0 notices=0 last=none\n"
                f"linux: Telegram scheduled first local=69 top={top}\n"
                "linux: Telegram runtime us first enter=60 dispatch=5 service=3 "
                "rotate_timer=1 rotate_syscall=1 parked=0 local_reply=2\n"
                f"linux: Telegram dispatch us first top={top}\n"
                "linux: Telegram timer samples first client=3 linker=0 libc=0 "
                "qt=0 text=0 wayland=0 other=1\n")
        entries = ""
        for label, zero, us, partial, full in (
                ("timer main", 2, 16, 0, 0), ("timer worker", 0, 0, 0, 1),
                ("timer child", 1, 2, 0, 0), ("syscall main", 1, 1, 1, 0),
                ("syscall worker", 2, 13, 0, 0), ("syscall child", 0, 0, 0, 0)):
            entries += (f"linux: Telegram enter first {label} zero={zero} zero_us={us} "
                        f"partial={partial} partial_us={partial * 8} full={full} full_us={full * 20} "
                        f"local={full * 64 + partial * 5} compared=0 same=0\n")
        rows = [f"linux: Telegram Wayland phase first {phase} main_us={main} worker_us={worker} "
                f"child_us={child} timers={timers} syscalls={syscalls} local={local} client={client}\r\n"
                for phase, main, worker, child, timers, syscalls, local, client in (
                    ("connect", 16, 0, 2, 3, 0, 0, 2), ("configure", 0, 0, 0, 0, 0, 0, 0),
                    ("snapshot", 8, 20, 0, 1, 1, 69, 1), ("accept", 1, 13, 0, 0, 3, 0, 0))]
        phases = "".join(rows)
        legacy = log + entries
        self.assertNotIn("by_wayland", collect(legacy, False)["runtime_us"])
        report = collect(legacy + phases, False)["runtime_us"]["by_wayland"]
        self.assertEqual([row["enter_us"] for row in report.values()], [18, 0, 28, 14])
        self.assertEqual(report["snapshot"]["local"], 69)
        self.assertEqual(report["connect"]["client"], 2)
        marker = "linux: Telegram leader first turns={ord}\n"
        marked = legacy + marker.format(ord=1)
        with self.assertRaises(ValueError):
            collect(marked + phases, False)
        # Reassign all three connection timers to configure. Only two
        # of those stops belong to the main thread.
        reordered = (rows[1].replace("first configure ", "first connect ")
                     + rows[0].replace("first connect ", "first configure ")
                     + "".join(rows[2:]))
        self.assertEqual(collect(marked + reordered, False)["leader_turns"], 1)
        with self.assertRaisesRegex(ValueError, "batch handoffs"):
            collect(marked.replace("leader first turns=1", "leader first turns=1 batches=1") + reordered, False)
        with self.assertRaises(ValueError):
            collect(legacy + marker.format(ord=3) + reordered, False)
        lf_report = collect(legacy + phases.replace("\r", ""), False)
        self.assertEqual(report, lf_report["runtime_us"]["by_wayland"])
        peers = [
            f"linux: Telegram peer first {phase} queued={queued} futex={futex} poll=0 "
            f"io=0 sleep=0 other=0 missing=0 queued_full={full} main_ready={ready}\r\n"
            for phase, queued, futex, full, ready in (
                ("connect", 0, 0, 0, 16), ("configure", 0, 0, 0, 0),
                ("snapshot", 20, 0, 20, 7), ("accept", 1, 12, 0, 0))]
        both = "".join(a + b for a, b in zip(rows, peers))
        annotated = collect(legacy + both, False)["runtime_us"]["by_wayland"]
        self.assertEqual(annotated["snapshot"]["queued_full_us"], 20)
        self.assertEqual(annotated["accept"]["worker_wait_us"]["futex"], 12)
        self.assertEqual(annotated["connect"]["main_with_ready_peer_us"], 16)
        self.assertNotIn("leader_timers", annotated["connect"])
        bursts = [f"linux: Telegram burst first {phase} paired=0 runs={runs} redirected=0 "
                  f"longest_us={us} block_us={us} exact=[{runs * 2}, {us}, {us}] "
                  "block=[0, 0, 0] page=[0, 0, 0] cross=[0, 0, 0]\r\n"
                  for phase, runs, us in (("connect", 1, 16), ("configure", 0, 0),
                                          ("snapshot", 0, 0), ("accept", 0, 0))]
        measured = "".join(a + b + c for a, b, c in zip(rows, peers, bursts))
        details = collect(legacy + measured, False)["runtime_us"]["by_wayland"]
        self.assertEqual(details["connect"]["leader_timers"]["exact"],
                         dict(count=2, us=16, ready_us=16))
        for bad in (bursts[0], measured + bursts[-1], measured.replace(bursts[0], ""),
                    both + "".join(bursts), phases + "".join(bursts),
                    measured.replace("burst first configure", "burst first connect"),
                    measured.replace("runs=1", "runs=01"), measured.replace("runs=1", "runs=0"),
                    measured.replace("longest_us=16", "longest_us=15"),
                    measured.replace("block_us=16", "block_us=17"),
                    measured.replace("redirected=0", "redirected=1", 1),
                    measured.replace("[2, 16, 16]", "[2, 16, 17]"),
                    measured.replace("[2, 16, 16]", "[2, 16, 15]"),
                    measured.replace("[2, 16, 16]", "[1, 16, 16]"),
                    measured.replace("[0, 0, 0]", "[0, 1, 0]", 1),
                    measured.replace("paired=0", "paired=18446744073709551616", 1),
                    measured.replace("paired=0", "paired=1", 1),
                    measured.replace("cross=[0, 0, 0]", "cross=[0, 0, 0] extra=1")):
            with self.subTest(log=bad), self.assertRaises(ValueError):
                collect(legacy + bad, False)
        for bad in (peers[0], both + peers[-1], both.replace(peers[1], ""),
                    phases + "".join(peers), both.replace("peer first accept", "peer first connect"),
                    both.replace("futex=12", "futex=13"), both.replace("main_ready=16", "main_ready=17"),
                    both.replace("queued=20", "queued=020"), both.replace("queued_full=20", "queued_full=21"),
                    both.replace("missing=0", "missing=18446744073709551616"),
                    both.replace(peers[-1], peers[-1].replace("queued_full=0", "queued_full=1"))):
            with self.subTest(peer=bad[-200:]), self.assertRaises(ValueError):
                collect(legacy + bad, False)
        for bad in (log + phases, log + phases + entries, legacy + phases + rows[0],
                    legacy + "".join(rows[1:]), legacy + "".join(rows[::-1]),
                    legacy + "linux: Telegram stop elapsed_ms=1500\n" + phases):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                collect(bad, False)
        for old, new in (("configure", "connect"), ("first accept", "stop accept"),
                         ("main_us=8 worker_us=20", "main_us=9 worker_us=19"),
                         ("child_us=2", "child_us=0"), ("timers=3", "timers=4"),
                         ("client=2", "client=4"), ("client=1", "client=0"),
                         ("syscalls=3", "syscalls=1"), ("local=69", "local=68"),
                         ("local=69", "local=18446744073709551616"),
                         ("client=0", "client=00"), ("timers=0", "timers=0 extra=1")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                collect(legacy + phases.replace(old, new), False)
        # Totals alone cannot catch execution moved into a phase with no stops.
        for field in ("client", "local", "main_us"):
            empty = rows[1].replace(f"{field}=0", f"{field}=1")
            value = report["snapshot"][field]
            shorter = rows[2].replace(f"{field}={value}", f"{field}={value - 1}")
            with self.subTest(field=field), self.assertRaises(ValueError):
                collect(legacy + rows[0] + empty + shorter + rows[3], False)

    def test_leader_timer_profile_separates_paired_stops_and_ready_neighbors(self):
        read = runpy.run_path(str(ROOT / "elf_telegram.py"))["leader_timer_profile"]
        log = ("linux: Telegram peer first configure queued=0\n"
               "linux: Telegram burst first configure paired=1 runs=2 redirected=1 "
               "longest_us=25 block_us=10 exact=[2, 3, 0] block=[1, 7, 2] "
               "page=[1, 11, 11] cross=[1, 14, 0]\n")
        row = dict(timers=6, syscalls=1, main_with_ready_peer_us=13, main_us=35)
        main = dict(zero=6, zero_us=35)
        phases = dict(configure=row.copy())
        read(log, phases, main)
        info = phases["configure"]["leader_timers"]
        self.assertEqual(info["block"], dict(count=1, us=7, ready_us=2))
        self.assertEqual((info["paired"], info["redirected"]), (1, 1))
        for altered in (dict(row, timers=5), dict(row, syscalls=0),
                        dict(row, main_with_ready_peer_us=12), dict(row, main_us=34)):
            with self.assertRaises(ValueError):
                read(log, dict(configure=altered), main)
        with self.assertRaises(ValueError):
            read(log, dict(configure=row.copy()), dict(main, zero_us=34))

    def test_native_measurements_require_the_kernel_window_and_matching_exit(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        collect = module["native_measurements"]
        log = "\n".join(module["NATIVE_CHECKS"]).replace(
            "verified profile=telegram ", "verified profile=telegram files=1019 mount_ms=305")
        log += ("\nlinux: Telegram first elapsed_ms=1390 calls=1579 timers=20 enosys=0 "
                "clients=2 protocol_errors=0 frames=1 releases=0 notices=0 last=none\n")
        self.assertEqual(collect(log, False)["calls"], 1579)
        self.assertNotIn("native_launch_us", collect(log, False))
        times = ("linux: Telegram launch us=1110 turns=5 outside=60 enter=10 inside=1000 "
                 "leave=40 max_gap=30\r\n")
        log = "linux: Telegram launch source registered\r\n" + log
        self.assertNotIn("native_launch_us", collect(log, False))
        measured = collect(log + times, False)["native_launch_us"]
        self.assertEqual(measured, dict(total=1110, turns=5, outside=60, enter=10,
                                         inside=1000, leave=40, max_gap=30))
        gaps = ("linux: Telegram gaps us polls=6 draw=19 service=1 network=1 disk=1 display=2 "
                "keyboard=6 pointer=5 poll=9 bridge=7 changes=1 layout=4 idle=4\r\n")
        self.assertEqual(collect(log + times + gaps, False)["desktop_gaps_us"]["draw"], 19)
        frames = ("linux: Telegram draw us submitted=2 build=4 render=7 "
                  "clean=1 clean_build=1 clean_render=2 quiet=3\r\n")
        values = collect(log + times + frames + gaps, False)["desktop_draw_us"]
        self.assertEqual((values["clean"], values["quiet"]), (1, 3))
        for bad in (frames, gaps + frames * 2, gaps + frames.replace("quiet=3", "quiet=4"),
                    gaps + frames.replace("clean=1", "clean=0"), gaps + frames[:-5]):
            with self.assertRaises(ValueError):
                collect(log + times + bad, False)
        for bad in (gaps, times + gaps * 2, times + gaps.replace("draw=19", "draw=20"),
                    times + gaps.replace("polls=6", "polls=4"), times + gaps[:-5]):
            with self.assertRaises(ValueError):
                collect(log + bad, False)
        for bad in (times * 2, times[:-6], times.replace("1110", "1111"),
                    times.replace("gap=30", "gap=61"), times.replace("gap=30", "gap=9"),
                    times.replace("turns=5", "turns=0"), times.replace("enter=10", "enter=-1")):
            with self.assertRaises(ValueError):
                collect(log + bad, False)
        with self.assertRaises(ValueError):
            collect(log, True)
        log += ("linux: Telegram stop elapsed_ms=5200 calls=8945 timers=50 enosys=0 "
                "clients=2 protocol_errors=0 frames=22 releases=4 notices=0 last=none\n")
        log += "desktop job telegram exit=0 slices=320 pid=1\n"
        self.assertEqual(collect(log, True)["stop"]["calls"], 8945)
        self.assertEqual(collect(log, True)["files"], 1019)
        keys = "linux: Telegram keyboard stop strokes=1\r\n"
        reopened = log.replace("releases=4", "releases=5")
        self.assertEqual(collect(reopened + keys, True, keyboard=True)["stop"]["keys"], 1)
        for bad in (log + keys, reopened, reopened + keys + keys,
                    reopened + keys.replace("strokes=1", "strokes=2")):
            with self.assertRaises(ValueError):
                collect(bad, True, keyboard=True)
        with self.assertRaises(ValueError):
            collect(log, False, keyboard=True)
        self.assertEqual(module["desktop_command"]("telegram", direct=True, tcp=True),
                         "bg telegram --tcp")
        with self.assertRaises(ValueError):
            module["desktop_command"]("telegram", tcp=True)
        counters = ("linux: Telegram tcp first started=0 connected=0 sent=0 received=0 denied=0\n"
                    "linux: Telegram tcp stop started=2 connected=0 sent=0 received=0 denied=1\n"
                    "linux: Telegram ip stop stream=4 dgram=0 netlink=0 interface=0 connect=4 "
                    "bind_errors=0 option_errors=0 open_errno=0 connect_errno=101\n")
        active = log.replace("network=offline", "network=tcp") + counters
        self.assertEqual(collect(active, True, tcp=True)["tcp_stop"]["started"], 2)
        for bad in (log, log + counters, active.replace("started=2", "started=0"),
                    active.replace("sent=0", "sent=1"), active + counters,
                    active.replace("bind_errors=0", "bind_errors=1"),
                    active.replace("option_errors=0", "option_errors=1"),
                    active.replace("connect=4", "connect=1"),
                    active.replace("Telegram ip stop", "Telegram ip first"),
                    active.replace("started=2 connected=0", "started=1 connected=2")):
            with self.assertRaises(ValueError):
                collect(bad, True, tcp=True)
        with self.assertRaises(ValueError):
            collect(log + counters, True)
        with self.assertRaises(ValueError):
            collect(active, True, launcher=True, tcp=True)
        request = "desktop: launcher requested telegram\n"
        grant = "desktop: launcher granted telegram public TCP once\n"
        launched = request + log
        self.assertEqual(collect(launched, True, True)["files"], 1019)
        self.assertEqual(collect(request + grant + active, True, True, True)["tcp_stop"]["started"], 2)
        for bad in (request + active, request + grant + grant + active, grant + request + active,
                    request + active + grant, request + grant + active + "linux: Telegram mapped private root sdk=0 network=offline"):
            with self.assertRaises(ValueError):
                collect(bad, True, launcher=True, tcp=True)
        for bad in (grant + launched, launched + grant):
            with self.assertRaises(ValueError):
                collect(bad, True, launcher=True)
        for bad in (log, launched + "desktop: load terminal pid=1",
                    launched + "desktop: builtin terminal opened window=1"):
            with self.assertRaises(ValueError):
                collect(bad, True, True)
        for bad in (log.replace("clients=2", "clients=0"), log.replace("calls=1579", "calls=0"),
                    log.replace("sdk=0", "sdk=1"), log.replace("exit=0", "exit=139"),
                    log + "[app] elf:", log + "desktop: load elf pid=7",
                    log.replace("libraries=384", "libraries=383"), log.replace("source_files=0", "source_files=1"),
                    log.replace("enosys=0", "enosys=1", 1), log.replace("releases=4", "releases=3"),
                    log.replace("timers=50 enosys=0", "timers=50 enosys=1"),
                    log.replace("calls=8945", "calls=50"), log.replace("frames=22", "frames=1"),
                    log.replace("Telegram stop", "Telegram running"), log + log,
                    log.replace("errors=0", "errors=3"), log.replace("mount_ms=305", "mount_ms=1500")):
            with self.assertRaises(ValueError):
                collect(bad, True)


class DesktopLatency(unittest.TestCase):
    def test_cold_sampling_obeys_the_deadline_without_waiting_for_stats(self):
        from unittest.mock import patch
        sample = runpy.run_path(str(ROOT / "elf_telegram.py"))["visual_samples"]
        waits = []
        def wait_cycles():
            waits.append(2)

        with patch("time.monotonic", side_effect=[2, 2, 2.1, 2.2, 2.3, 3]), \
                patch("time.sleep") as pause:
            self.assertEqual(list(sample(1, True, 3, wait_cycles)), [0, 1])
            self.assertEqual(pause.call_count, 2)
            self.assertEqual(waits, [])
        with patch("time.monotonic", side_effect=[1, 121]):
            self.assertEqual(list(sample(1, True, 1000, wait_cycles)), [])
        self.assertEqual(list(sample(3, False, 4, wait_cycles)), [0, 1, 2])
        self.assertEqual(waits, [2, 2, 2])

    def test_surface_copy_counts_distinguish_accepted_and_transferred_bytes(self):
        cost = runpy.run_path(str(ROOT / "elf_telegram.py"))["surface_costs"]
        base = ("linux: Telegram frame costs stop turns=101 active_ms=56 copy_ms=23 "
                "commits=22 replaced=0 reused=21 bytes=59834368")
        self.assertIsNone(cost(base, "first", 1))
        self.assertNotIn("copied_bytes", cost(base, "stop", 22))
        sample = base + " copied_bytes=43705200 partial_commits=13\r\n"
        self.assertEqual(cost(sample, "stop", 22)["copied_bytes"], 43705200)
        for invalid in [sample + sample, sample.replace("43705200", "0"),
                        sample.replace("13", "22"), sample.replace("13", "0"),
                        sample.replace("43705200", "59834369"), sample.replace("commits=22", "commits=1")]:
            with self.assertRaises(ValueError):
                cost(invalid, "stop", 22)

    def test_release_timestamp_excludes_hold_and_settling_wait(self):
        from unittest.mock import patch
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        buttons = []
        pauses = []

        class Qmp:
            def call(self, operation, *, events):
                for event in events:
                    if event["type"] == "btn":
                        buttons.append(event["data"]["down"])

        with patch("time.monotonic_ns", side_effect=[1000, 1900]):
            edges = module["click_edges"](Qmp(), 600, 380, pauses.append)
        self.assertEqual(edges, (1000, 1900))
        self.assertEqual(buttons, [True, False])
        self.assertEqual(pauses, [.35, .9])

    def test_short_welcome_input_still_delivers_both_edges_exactly_once(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        for quick, waits in [(False, [.35, .9]), (True, [.025, .065])]:
            events_seen, pauses = [], []

            class Qmp:
                def call(self, operation, *, events):
                    events_seen.extend(events)

            module["welcome_input"](Qmp(), 601, 380, quick, pauses.append)
            self.assertEqual([e["type"] for e in events_seen], ["abs", "abs", "btn", "btn"])
            self.assertEqual([e["data"]["down"] for e in events_seen[2:]], [True, False])
            self.assertEqual(pauses, waits)

    def test_short_click_requires_consistent_observations_including_the_login(self):
        measure = runpy.run_path(str(ROOT / "qemu-elf.py"))["input_observations"]
        timings = dict(launch_to_stable_controls=1900, launch_to_input_down=1926,
                       launch_to_input_up=1992.001, launch_to_input_repaint=2000, launch_to_login=2222,
                       press_to_repaint=74, release_to_repaint=8, release_to_login=230)
        self.assertEqual(measure(timings, True), dict(
            mode="short", target_to_down_ms=26, hold_ms=66.001,
            release_to_repaint_ms=8, release_to_login_ms=230))
        self.assertEqual(measure(timings, False)["mode"], "standard")
        for key, value in (("launch_to_input_down", 1899), ("launch_to_input_up", 1989),
                           ("release_to_repaint", True), ("press_to_repaint", 73.99),
                           ("launch_to_login", float("inf")), ("release_to_login", None)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                measure({**timings, key: value}, True)

    def test_small_final_configure_keeps_same_welcome_target(self):
        same = runpy.run_path(str(ROOT / "elf_telegram.py"))["restored_button"]
        original = (901, 616, 291)
        self.assertTrue(same(original, original))
        self.assertTrue(same(original, (901, 613, 297)))
        for wrong in [None, (901, 610, 291), (906, 616, 291), (901, 616, 282)]:
            self.assertFalse(same(original, wrong))

    def test_dock_restore_never_accepts_a_restart_or_new_window(self):
        same = runpy.run_path(str(ROOT / "elf_telegram.py"))["same_window"]
        log = """desktop: load telegram pid=41 mapping+image=3ms
desktop: native window opened telegram pid=41 mount_ms=22
linux: Telegram mapped private root sdk=0 network=offline
linux: Wayland view presented 720x500 elapsed_ms=432
"""
        self.assertEqual(same(log), 41)
        self.assertEqual(same("TG1 request\nTG1 pid=41 3 0\n" + log.split("\n", 1)[1]), 41)
        for invalid in [log + log, log.replace("opened telegram pid=41", "opened telegram pid=42"),
                        log + "desktop job telegram exit=0", log + "linux: Wayland view presented 720x500",
                        log.replace("mapped private root", "unavailable")]:
            with self.assertRaises(ValueError):
                same(invalid)

    def test_visual_clock_samples_the_screen_before_recognition(self):
        from unittest.mock import patch
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        frames = iter(["splash", "welcome"])
        steps, now = [], [100]
        clock = module["FRAME"]

        class Qmp:
            def call(self, *args, **kwargs):
                now[0] += 50

        def capture(name, *, timed):
            stamp = clock["screendump"](Qmp(), name, timed=timed)
            now[0] += 1_000_000  # PPM parsing
            return next(frames), stamp

        def accept(frame):
            steps.append(frame)
            now[0] += 100_000  # Recognition
            return frame == "welcome"

        with patch("time.monotonic", return_value=2), patch("time.sleep"), \
                patch("time.monotonic_ns", side_effect=lambda: now[0]):
            frame, prior, sample = module["first_picture"](capture, "welcome", accept, 4)
            self.assertEqual(frame, "welcome")
            self.assertEqual(prior, (100, 150))
            self.assertEqual(sample, (1_100_150, 1_100_200))
            self.assertEqual(now[0], 2_200_200)
            self.assertEqual(steps, ["splash", "welcome"])
            with self.assertRaises(TimeoutError):
                module["first_picture"](lambda name: self.fail("late capture"), "welcome", accept, 1)


class DesktopLink(unittest.TestCase):
    def setUp(self):
        self.link = runpy.run_path(str(ROOT / "desktop_tcp_peer.py"))
        self.local = bytes.fromhex("525400ca4401")
        self.target = bytes((192, 0, 2, 15))
        self.peer = self.link["Peer"]()

    def test_isolated_lease_issues_router_for_guest_only(self):
        import struct
        link = self.link
        for request, response in [(1, 2), (3, 5)]:
            data = bytearray(300)
            data[:3] = bytes((1, 1, 6))
            data[4:8] = b"ABCD"
            data[28:34] = self.local
            data[236:243] = link["COOKIE"] + bytes((53, 1, request))
            segment = struct.pack("!HHHH", 68, 67, 8 + len(data), 0) + data
            self.assertIsNone(link["lease"](bytes(6), segment))
            self.assertIsNone(link["lease"](self.local, segment[:-1]))
            lease = link["lease"](self.local, segment)[42:]
            self.assertEqual(lease[4:8], b"ABCD")
            self.assertEqual(lease[16:20], link["ADDRESS"])
            self.assertEqual(lease[242], response)
            self.assertIn(bytes((3, 4)) + link["GATEWAY"], lease[243:])

    def segment(self, flags, seq, ack, data=b"", port=443):
        import struct
        link = self.link
        dst, src = self.target, link["ADDRESS"]
        packet = struct.pack("!HHIIBBHHH", 50001, port, seq, ack, 80, flags, 8192, 0, 0) + data
        check = link["checksum"](link["pseudo"](src, dst, 6, len(packet)) + packet)
        segment = packet[:16] + struct.pack("!H", check) + packet[18:]
        ip = link["ipv4"](link["MAC"], src, dst, 6, segment)
        return ip[:6] + self.local + ip[12:]

    def test_link_counts_once_on_retransmission_and_drops_invalid_packets(self):
        import struct
        syn = self.segment(2, 0xffffffff, 0)
        for invalid in [b"", syn[:24], syn[:-1], syn[:-1] + b"\x03", self.segment(2, 1, 0, port=25)]:
            self.assertIsNone(self.peer.answer(invalid))
        reply = self.peer.answer(syn)
        self.assertEqual(self.peer.answer(syn), reply)
        self.assertEqual(len(reply), 54)
        tx, rx = struct.unpack_from("!II", reply, 38)
        self.assertEqual(rx, 0)
        self.assertEqual(reply[47], 18)
        self.assertIsNone(self.peer.answer(self.segment(16, 0, tx + 1)))
        packet = self.segment(24, 0, tx + 1, b"example")
        for _ in range(2):
            ack = self.peer.answer(packet)
            self.assertEqual(len(ack), 54)
            self.assertEqual(int.from_bytes(ack[42:46], "big"), 7)
        self.assertEqual(self.peer.totals, {"syn": 1, "established": 1, "data": 7})
        self.assertIsNone(self.peer.answer(self.segment(4, 7, tx + 1)))
        self.assertIsNone(self.peer.answer(packet))

    def test_socketpair_is_local_and_no_external_network_is_attached(self):
        import socket
        probe = runpy.run_path(str(ROOT / "qemu-elf.py"))
        self.assertEqual(probe["network_devices"]("telegram-desktop", True), [])
        with self.assertRaises(ValueError):
            probe["network_devices"]("chromium", True)
        with self.link["isolated"]() as (fd, received):
            with socket.fromfd(fd, socket.AF_UNIX, socket.SOCK_STREAM) as guest:
                guest.settimeout(3)
                frame = self.segment(2, 42, 0)
                guest.sendall(len(frame).to_bytes(4, "big") + frame)
                with guest.makefile("rb") as stream:
                    self.assertEqual(int.from_bytes(stream.read(4), "big"), 54)
                    self.assertEqual(stream.read(54)[47], 18)
            self.assertEqual(received, {"syn": 1, "established": 0, "data": 0})


class DemandLibraries(unittest.TestCase):
    """The content counters and the independent backend clock must both agree."""

    def setUp(self):
        self.guest = runpy.run_path(str(ROOT / "elf_telegram.py"))
        self.host = runpy.run_path(str(ROOT / "qemu-elf.py"))
        self.medium = dict(device="p", mode="demand-libraries", before_menu=512, before_enter=512,
                           after_inventory=35426304, after_loading=315896320, after_read=338702848)
        self.log = """linux: Telegram launch source registered
TG1 request
TG1 pid=1 0 0
TG1 ns 1 8 12 1 1 1 1 1 1 2 0
desktop: native window opened telegram pid=1 mount_ms=1
linux: Telegram progress visible
linux: Telegram package read path=/pkg/telegram.ready bytes=354961776
linux: Telegram demand inventory packages_reads=168 completed_bytes=35425280
linux: Telegram demand loading requests=1206 requested_bytes=315895296 packages_reads=1239 completed_bytes=315895296
linux: Telegram demand mapped requests=1206 requested_bytes=315895296 packages_reads=1239 completed_bytes=315895296
linux: Telegram mapped private root sdk=0 network=offline elapsed_ms=767
linux: Telegram demand running requests=1293 requested_bytes=338701824 packages_reads=1326 completed_bytes=338701824
linux: Wayland view presented 720x504 elapsed_ms=840
linux: Telegram demand first requests=1293 requested_bytes=338701824 packages_reads=1326 completed_bytes=338701824
linux: Telegram first elapsed_ms=840 calls=799 timers=80 enosys=0 clients=2 protocol_errors=0 frames=1 releases=0 notices=0 last=none
linux: Wayland view updated after pointer input
linux: Telegram demand stop requests=1293 requested_bytes=338701824 packages_reads=1326 completed_bytes=338701824
linux: Telegram stop elapsed_ms=1800 calls=990 timers=100 enosys=0 clients=2 protocol_errors=0 frames=17 releases=4 notices=0 last=none
desktop job telegram exit=0 slices=310 pid=1
"""

    def clustered_log(self):
        history = {"loading": (0, 0, 0, 0, 0), "mapped": (2, 0, 0, 262656, 0),
                   "running": (20, 3, 2, 787968, 12), "first": (30, 4, 5, 1050624, 14),
                   "stop": (30, 4, 5, 1050624, 14)}
        lines = []
        for line in self.log.splitlines():
            if "demand mapped" in line:
                line = line.replace("1206", "1207").replace("1239", "1241").replace("315895296", "316157952")
            lines.append(line)
            if not line.startswith("linux: Telegram demand ") or (phase := line.split()[3]) not in history:
                continue
            pages, reads, fetches, issued, data = history[phase]
            blocks = int(line.split()[4].split("=")[1]) - 1
            live = int(bool(reads))
            lines.extend((
                f"linux: Telegram primary {phase} pages={pages} read_faults={reads} "
                f"fetch_faults={fetches} requested_bytes={issued}",
                f"linux: Telegram readonly {phase} pages={data} read_faults={reads}",
                f"linux: Telegram paging {phase} blocks={blocks} repeated=2 reread_bytes=525312 "
                f"read_us=41 verify_us=71 publish_us=13 fault_us={live * 25} peak_fault_us={live * 9}",
                f"linux: Telegram cluster {phase} batches={live * 2} pages={live * 14} max_pages={live * 9}",
                f"linux: Telegram reuse {phase} faults={live} pages={live * 5}"))
        log = "\r\n".join(lines) + "\r\n"
        return log

    def test_cold_window_returns_only_excess_blocks_at_first_frame(self):
        lines = []
        for line in self.clustered_log().splitlines():
            if line.startswith("linux: Telegram cluster "):
                phase = line.split()[3]
                shown = phase in ("first", "stop")
                peak = {"loading": 142, "mapped": 143}.get(phase, 512)
                active = 256 if shown else peak
                lines.append(f"linux: Telegram window {phase} active_blocks={active} peak_blocks={peak} "
                             f"released_blocks={peak - active} trim_us={553 * shown}")
            lines.append(line)
        log = "\r\n".join(lines) + "\r\n"
        check = self.guest["native_measurements"]
        medium = dict(self.medium, demand_primary=True, demand_readonly=True, demand_cluster=True,
                      demand_reuse=True, demand_window512=True)
        result = check(log, True, True, demand_medium=medium.copy())["primary_costs"]
        self.assertEqual(result["first"]["window"]["released_blocks"], 256)
        self.assertEqual(result["first"]["reuse"]["pages"], 5)
        standalone = "\n".join(s for s in lines if "Telegram reuse " not in s)
        result = check(standalone, True, True, demand_medium=dict(medium, demand_reuse=False))
        self.assertEqual(result["primary_costs"]["stop"]["window"]["trim_us"], 553)
        small = log.replace("blocks=512", "blocks=192").replace("active_blocks=256", "active_blocks=192")
        small = small.replace("released_blocks=256", "released_blocks=0")
        check(small, True, True, demand_medium=medium.copy())
        for before, after in (("window first", "window running"),
                              ("window mapped", "misplaced mapped"),
                              ("window first active_blocks=256", "window first active_blocks=257"),
                              ("window running active_blocks=512", "window running active_blocks=256"),
                              ("peak_blocks=512", "peak_blocks=513"),
                              ("peak_blocks=143", "peak_blocks=140"),
                              ("released_blocks=0 trim_us=0", "released_blocks=1 trim_us=1"),
                              ("released_blocks=256", "released_blocks=255"),
                              ("released_blocks=256", "released_blocks=0")):
            with self.subTest(before=before, after=after), self.assertRaises(ValueError):
                self.assertIn(before, log)
                check(log.replace(before, after), True, True, demand_medium=medium.copy())
        for wrong in (log.replace("trim_us=553", "trim_us=400", 1), self.clustered_log(),
                      log + next(l for l in lines if "window stop" in l) + "\n"):
            with self.assertRaises(ValueError):
                check(wrong, True, True, demand_medium=medium.copy())
        with self.assertRaises(ValueError):
            check(log, True, True, demand_medium=dict(medium, demand_window512=False))
        with self.assertRaises(ValueError):
            check(log, True, True, demand_medium=dict(medium, demand_cluster=False))

    def sector_log(self):
        # Initial data and final byte counters from a direct cold launch.
        # Keep the same request sizes, combine each final sector into its command.
        phases = {"inventory": (136, 35_425_280, 32), "loading": (203, 52_965_888, 35),
                  "mapped": (204, 53_228_544, 36), "running": (798, 209_143_296, 429),
                  "first": (798, 209_143_296, 429), "stop": (907, 237_767_680, 528)}
        medium = dict(self.medium, demand_primary=True, demand_readonly=True, demand_cluster=True,
                      demand_reuse=True, demand_window512=True, demand_borrow=True, demand_sector=True,
                      after_loading=52_966_912, after_read=237_768_704)
        lines = []
        for line in self.clustered_log().splitlines():
            if line.startswith("linux: Telegram demand "):
                phase = line.split()[3]
                count, size, wide = phases[phase]
                fields = "" if phase == "inventory" else f"requests={count} requested_bytes={size} "
                lines.append(f"linux: Telegram sector {phase} extended={wide}")
                line = f"linux: Telegram demand {phase} {fields}packages_reads={count} completed_bytes={size}"
            elif line.startswith("linux: Telegram paging "):
                line = line.replace(line.split()[4], f"blocks={count-1}")
            elif line.startswith("linux: Telegram cluster "):
                shown = phase in ("first", "stop")
                peak = min(count-1, 512)
                active = 256 if shown else peak
                lines.append(f"linux: Telegram window {phase} active_blocks={active} peak_blocks={peak} "
                             f"released_blocks={peak-active} trim_us={int(shown)}")
            lines.append(line)
            if line.startswith("linux: Telegram reuse "):
                live = int(phase in ("running", "first", "stop"))
                lines.append(f"linux: Telegram borrow {phase} faults={live*3} pages={live*12} joined={live}")
        return "\r\n".join(lines) + "\r\n", medium

    def test_larger_publication_needs_a_confirmed_direct_span_in_exactly_one_digest(self):
        base, medium = self.sector_log()
        check = self.guest["native_measurements"]
        medium["demand_block"] = True
        with self.assertRaises(ValueError):
            check(base, True, True, demand_medium=medium.copy())
        import re
        log = base.replace("batches=2 pages=14 max_pages=9", "batches=2 pages=68 max_pages=63")
        without_coverage = log
        log = re.sub(r"(linux: Telegram readonly [a-z]+ pages=(\d+) read_faults=\d+)",
                     r"\1 distinct=\2", log)
        self.assertNotEqual(without_coverage, log)
        for phase, pages, count in (("running", 20, 3), ("first", 30, 7), ("stop", 30, 7)):
            log = log.replace(f"primary {phase} pages={pages}", f"primary {phase} pages={70+count}")
            log = log.replace(f"borrow {phase} faults=3 pages=12", f"borrow {phase} faults={count} pages={62+count}")
        result = check(log, True, True, demand_medium=medium.copy())
        self.assertEqual(result["primary_costs"]["first"]["cluster"]["max_pages"], 63)
        first = result["primary_pages"]["first"]
        self.assertEqual(first["readonly_distinct"], first["readonly_pages"])
        for bad in (re.sub(r" distinct=\d+", "", log),
                    log.replace("distinct=0", "distinct=1", 1),
                    re.sub(r"distinct=\d+", "distinct=23428", log),
                    re.sub(r"distinct=\d+", "distinct=0", log)):
            with self.assertRaises(ValueError):
                check(bad, True, True, demand_medium=medium.copy())
        for old, new in (("max_pages=63", "max_pages=64"), ("max_pages=63", "max_pages=16"),
                         ("batches=2 pages=68", "batches=2 pages=127"),
                         ("borrow running faults=3 pages=65", "borrow running faults=1 pages=65"),
                         ("reuse running faults=1 pages=5", "reuse running faults=1 pages=64")):
            with self.assertRaises(ValueError):
                check(log.replace(old, new), True, True, demand_medium=medium.copy())
        for value in (False, 1, "true"):
            with self.assertRaises(ValueError):
                check(log, True, True, demand_medium=dict(medium, demand_block=value))

        # The mapping experiment is also independent of 513-sector commands.
        original = "\n".join(line for line in log.splitlines() if not line.startswith("linux: Telegram sector "))
        for count, wide in ((136, 32), (203, 35), (204, 36), (798, 429), (907, 528)):
            original = original.replace(f"packages_reads={count}", f"packages_reads={count+wide}")
        result = check(original, True, True, demand_medium=dict(medium, demand_sector=False))
        self.assertNotIn("extended", result["library_reads"]["first"])

    def test_file_coverage_is_unique_across_processes_but_publications_can_repeat(self):
        check = self.guest["native_measurements"].__globals__["check_readonly_coverage"]
        check(24_979, 14_609, 10_370, 10_370)
        check(25_484, 14_609, 24_979, 14_609)
        for broken in ((24_979, 23_428, 0, 0), (12, 6, 11, 3), (8, 0, 0, 0),
                       (8, 9, 0, 0), (8, 4, 7, 5), (1, True, 0, 0)):
            with self.assertRaisesRegex(ValueError, "distinct"):
                check(*broken)

    def test_one_command_per_requested_block_keeps_the_full_direct_profile(self):
        log, medium = self.sector_log()
        check = self.guest["native_measurements"]
        data = check(log, True, True, demand_medium=medium.copy())
        first = data["library_reads"]["first"]
        self.assertEqual((first["requests"], first["packages_reads"], first["extended"]), (798, 798, 429))
        self.assertEqual(data["primary_costs"]["first"]["borrow"]["joined"], 1)
        for mode in ("sector", "window512", "borrow", "cluster", "reuse", "primary", "readonly"):
            with self.assertRaises(ValueError):
                check(log, True, True, demand_medium=dict(medium, **{"demand_" + mode: False}))
        for old, new in (("sector inventory", "missing inventory"),
                         ("sector loading", "sector mapped"), ("sector running", "sector first"),
                         ("sector first", "sector first\r\nlinux: Telegram sector first"),
                         ("extended=32", "extended=31"), ("extended=36", "extended=036"),
                         ("extended=429", "extended=428"), ("extended=429", "extended=430"),
                         ("extended=528", "extended=529"), ("packages_reads=798", "packages_reads=799"),
                         ("requests=798", "requests=797"), ("209143296", "209143808"),
                         ("primary first", "primary mapped"), ("borrow first", "absent first")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                check(log.replace(old, new), True, True, demand_medium=medium.copy())
        with self.assertRaises(ValueError):
            check(log, True, True, demand_medium=dict(medium, before_enter=1024))

    def test_direct_install_and_crossing_pages_are_never_counted_as_reuse(self):
        lines = []
        for line in self.clustered_log().splitlines():
            lines.append(line)
            if line.startswith("linux: Telegram reuse "):
                phase = line.split()[3]
                live = int(phase not in ("loading", "mapped"))
                lines.append(f"linux: Telegram borrow {phase} faults={live * 3} pages={live * 12} joined={live}")
        log = "\n".join(lines)
        medium = dict(self.medium, demand_primary=True, demand_readonly=True, demand_cluster=True,
                      demand_reuse=True, demand_borrow=True)
        check = self.guest["native_measurements"]
        result = check(log, True, True, demand_medium=medium.copy())
        self.assertEqual(result["primary_costs"]["first"]["borrow"]["joined"], 1)
        no_reuse = "\n".join(s for s in lines if "Telegram reuse " not in s)
        check(no_reuse, True, True, demand_medium=dict(medium, demand_reuse=False))
        for before, after in (("borrow mapped", "borrow first"), ("borrow first", "extra"),
                              ("borrow running faults=3", "borrow running faults=4"),
                              ("borrow first faults=3 pages=12", "borrow first faults=3 pages=29"),
                              ("borrow mapped faults=0", "borrow mapped faults=1"),
                              ("borrow stop faults=3 pages=12", "borrow stop faults=3 pages=11"),
                              ("joined=1", "joined=5")):
            with self.subTest(before=before), self.assertRaises(ValueError):
                self.assertIn(before, log)
                check(log.replace(before, after), True, True, demand_medium=medium.copy())
        with self.assertRaises(ValueError):
            check(log, True, True, demand_medium=dict(medium, demand_borrow=False))

    def test_cluster_and_reuse_counters_follow_each_sector_milestone(self):
        log = self.clustered_log()
        medium = dict(self.medium, demand_primary=True, demand_readonly=True, demand_cluster=True, demand_reuse=True)
        check = self.guest["native_measurements"]
        result = check(log, True, True, demand_medium=medium.copy())
        self.assertEqual(result["primary_costs"]["first"]["reuse"]["pages"], 5)
        self.assertNotIn("running", result["primary_costs"])
        for before, after in (("paging loading blocks=1205", "paging loading blocks=1206"),
                              ("reread_bytes=525312", "reread_bytes=525313"),
                              ("peak_fault_us=9", "peak_fault_us=26"),
                              ("cluster mapped batches=0", "cluster mapped batches=1"),
                              ("cluster first", "cluster running"),
                              ("reuse first", "reuse absent"),
                              ("reuse first faults=1", "reuse first faults=0"),
                              ("reuse stop faults=1 pages=5", "reuse stop faults=1 pages=4"),
                              ("pages=14 max_pages=9", "pages=14 max_pages=17")):
            with self.subTest(before=before), self.assertRaises(ValueError):
                check(log.replace(before, after), True, True, demand_medium=medium.copy())
        with self.assertRaises(ValueError):
            check(log, True, True, demand_medium=dict(medium, demand_reuse=False))

    def test_primary_counts_match_verified_bytes_and_successful_user_faults(self):
        log = []
        phases = {"loading": (0, 0, 0, 0), "mapped": (2, 0, 0, 262656),
                  "running": (7, 3, 2, 787968), "first": (12, 4, 5, 1050624),
                  "stop": (12, 4, 5, 1050624)}
        for line in self.log.splitlines():
            if "demand mapped" in line:
                line = line.replace("1206", "1207").replace("1239", "1241").replace("315895296", "316157952")
            log.append(line)
            if line.startswith("linux: Telegram demand ") and (phase := line.split()[3]) in phases:
                pages, reads, fetches, issued = phases[phase]
                log.append(f"linux: Telegram primary {phase} pages={pages} read_faults={reads} "
                           f"fetch_faults={fetches} requested_bytes={issued}")
        log = "\r\n".join(log) + "\r\n"
        check = self.guest["native_measurements"]
        medium = dict(self.medium, demand_primary=True)
        report = check(log, True, True, demand_medium=medium)
        self.assertEqual(report["primary_pages"], medium["primary_pages"])
        self.assertEqual(report["primary_pages"]["first"]["fetch_faults"], 5)
        self.assertNotIn("running", report["primary_pages"])
        full = []
        for line in log.splitlines():
            full.append(line)
            if line.startswith("linux: Telegram primary "):
                phase = line.split()[3]
                reads = phases[phase][1]
                full.append(f"linux: Telegram readonly {phase} pages={reads} read_faults={reads}")
        full = "\n".join(full)
        data = dict(self.medium, demand_primary=True, demand_readonly=True)
        self.assertEqual(check(full, True, True, demand_medium=data)
                         ["primary_pages"]["first"]["readonly_faults"], 4)
        with self.assertRaises(ValueError):
            check(full, True, True, demand_medium=medium)
        for value in (log, full.replace("readonly first", "readonly stop"),
                      full.replace("readonly mapped pages=0", "readonly mapped pages=1"),
                      full.replace("readonly stop pages=4", "readonly stop pages=3"),
                      full.replace("readonly first pages=4", "readonly first pages=0"),
                      full.replace("readonly first pages=4", "readonly first pages=7"),
                      full.replace("readonly first pages=4 read_faults=4", "readonly first pages=4 read_faults=0")):
            with self.assertRaises(ValueError):
                check(value, True, True, demand_medium=data.copy())
        with self.assertRaises(ValueError):
            check(log, True, True, demand_medium=self.medium.copy())
        for text in (self.log, log.replace("primary running", "primary first"),
                     log.replace("fetch_faults=5", "fetch_faults=0"),
                     log.replace("primary stop pages=12", "primary stop pages=11"),
                     log.replace("primary loading pages=0", "primary loading pages=1"),
                     log.replace("primary mapped pages=2", "primary mapped pages=1"),
                     log.replace("requested_bytes=262656", "requested_bytes=263168"),
                     log.replace("requested_bytes=787968", "requested_bytes=787967"),
                     log.replace("primary first pages=12", "primary first pages=10"),
                     log.replace("primary stop pages=12", "primary stop pages=-1"),
                     log.replace("primary running", "primary old"), log + "linux: Telegram primary "):
            with self.subTest(text=text), self.assertRaises(ValueError):
                check(text, True, True, demand_medium=dict(self.medium, demand_primary=True))

    def test_matches_client_visibility_and_sector_milestones_without_a_full_mount(self):
        self.guest["check_direct_source"](self.log, True, True)
        report = self.guest["native_measurements"](self.log, True, True, demand_medium=self.medium)
        self.assertNotIn("mount_ms", report)
        self.assertEqual(report["library_mapped_ms"], 767)
        self.assertEqual(report["library_reads"]["first"]["completed_bytes"], 338701824)
        self.assertEqual(self.medium["metadata_bytes"], 512)
        self.assertEqual(self.medium["full_transfer_bytes"], 354961920)
        keys = ("load", "open", "first_read", "inventory", "base_files", "mapped", "frame",
                "visible", "stable_controls", "input_repaint", "login")
        times = {"launch_to_" + key: i for i, key in enumerate(keys, 1)}
        measure = self.host["cold_observations"]
        self.assertEqual(measure(times, report, self.medium), dict(
            admission_ns=8, visible_ms=8, stable_controls_ms=9, responded_ms=10, login_ms=11))
        for key in keys:
            with self.subTest(key=key), self.assertRaises(ValueError):
                measure({k: v for k, v in times.items() if k != "launch_to_" + key}, report, self.medium)
        with self.assertRaises(ValueError):
            measure(times, report, dict(self.medium, phases={}))

    def test_direct_launch_rejects_wrong_or_mixed_sources_before_screen_capture(self):
        check = self.guest["check_direct_source"]
        for log in (self.log.replace("demand loading", "demand first"),
                    self.log.replace("demand mapped", "demand inventory"),
                    self.log.replace("network=offline", "network=tcp"),
                    self.log.replace("view presented", "missing"),
                    self.log + "linux: verified profile=telegram files=1019\n",
                    self.log + "pkg install finished\n"):
            with self.subTest(log=log[-60:]), self.assertRaises(ValueError):
                check(log, True, True)
        for native, demand in ((False, False), (True, False), (False, True)):
            with self.assertRaises(ValueError):
                check(self.log, native, demand)

    def test_rejects_replay_bad_totals_and_reads_before_input(self):
        parse = self.guest["library_reads"]
        for key, value in (("before_menu", 0), ("before_enter", 1024), ("device", "usb"),
                           ("mode", "direct"), ("after_inventory", 512), ("after_loading", 35426304),
                           ("after_read", 338701824), ("after_read", 338702848 + (8 << 20))):
            with self.subTest(key=key), self.assertRaises(ValueError):
                parse(self.log, {**self.medium, key: value})
        for old, new in (("demand first", "demand running"), ("demand loading", "demand stop"),
                         ("demand running", "demand mapped"), ("requests=1293", "requests=1327"),
                         ("requests=1206", "requests=335"), ("315895296", "315895295"),
                         ("completed_bytes=338701824", "completed_bytes=338701312"),
                         ("completed_bytes=35425280", "completed_bytes=99999999999"),
                         ("packages_reads=1326", "packages_reads=0"),
                         ("demand inventory", "demand inventory requests=1 requested_bytes=512"),
                         ("package read", "different file"), ("pid=1 0 0", "pid=1 0 1")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                self.guest["native_measurements"](self.log.replace(old, new), True, True,
                                                  demand_medium=self.medium.copy())
        for marker in ("linux: Telegram idle ", "linux: Telegram desktop table pinned ",
                       "linux: Telegram verification blocks=", "linux: Telegram USB body ",
                       "linux: Telegram demand bad", "linux: Telegram reading launch "):
            with self.assertRaises(ValueError):
                self.guest["native_measurements"](self.log + marker, True, True,
                                                  demand_medium=self.medium.copy())

    def test_preserves_strict_opt_in_and_offline_requirement(self):
        parse = self.guest["native_measurements"]
        with self.assertRaises(ValueError):
            parse(self.log, True, True)
        for closed, launcher, tcp, repeat in ((False, True, False, False), (True, False, False, False),
                                               (True, True, True, False), (True, True, False, True)):
            with self.assertRaises(ValueError):
                parse(self.log, closed, launcher, tcp, repeat=repeat, demand_medium=self.medium.copy())


class ColdDelivery(unittest.TestCase):
    def test_ahci_completions_include_the_sector_tail_and_exclude_the_header(self):
        measure = runpy.run_path(str(ROOT / "elf_telegram.py"))["body_transfers"]
        start = "linux: Telegram first sectors bytes=43520\r\n"
        end = "linux: Telegram desktop table pinned bytes=354961776 elapsed_ms=435\r\n"
        self.assertEqual(measure(start + end), {})
        usb = "linux: Telegram USB body commands=5416 bytes=354918400\r\n"
        self.assertEqual(measure(start + usb + end), {"usb": dict(commands=5416, bytes=354918400)})
        for bad in (usb + start + end, start + end + usb, start + usb + usb + end,
                    start + usb.replace("5416", "5415") + end, start + usb.replace("8400", "8000") + end,
                    start + usb.replace(" bytes", " paired=0 bytes") + end):
            with self.assertRaises(ValueError):
                measure(bad)
        for commands, pairs in ((678, 676), (1354, 0), (5416, 0)):
            middle = (f"linux: Telegram AHCI body commands={commands} paired={pairs} "
                      "bytes=354918400\r\n")
            log = start + middle + end
            self.assertEqual(measure(log), {"ahci": dict(commands=commands, paired=pairs, bytes=354918400)})
            for invalid in (start + usb + middle + end, middle + start + end, start + end + middle, middle + end,
                            start + middle, log + middle, log + end, log + start,
                            log.replace("43520", "43376"), log.replace("354918400", "354918256"),
                            log.replace("354961776", "354961920"), log.replace("paired=", "paired=-"),
                            log.replace(f"commands={commands}", "commands=677"),
                            log.replace(f"paired={pairs}", "paired=677")):
                with self.assertRaises(ValueError):
                    measure(invalid)

    def test_ahci_quad_commands_leave_the_tail_and_do_not_double_count_pairs(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        parse = module["body_transfers"]
        log = ("linux: Telegram first sectors bytes=43520\r\n"
               "linux: Telegram AHCI body commands=340 paired=0 quads=338 bytes=354918400\r\n"
               "linux: Telegram desktop table pinned bytes=354961776 elapsed_ms=435\r\n")
        self.assertEqual(parse(log), {"ahci": dict(commands=340, paired=0, quads=338, bytes=354918400)})
        legacy = log.replace("340 paired=0 quads=338", "678 paired=676 quads=0")
        self.assertEqual(parse(legacy), parse(legacy.replace(" quads=0", "")))
        for bad in ("339 paired=0 quads=338", "340 paired=1 quads=338", "340 paired=0",
                    "340 paired=0 quads=337", "678 paired=676 quads=338",
                    "340 paired=0 quads=-338", "340 paired=0 quads=338 quads=338"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                parse(log.replace("340 paired=0 quads=338", bad))
        valid = module["valid_ahci_commands"]
        block = 256 << 10
        for tail in (512, block):
            for extra, pairs, commands in ((0, 0, 2), (1, 0, 3), (2, 1, 3), (3, 1, 4)):
                total = (4 + extra) * block + tail
                self.assertTrue(valid(total, commands, pairs, 1))
                self.assertFalse(valid(total, commands - 1, pairs, 1))

    def test_body_times_partition_work_receive_transport_and_gaps(self):
        parse = runpy.run_path(str(ROOT / "elf_telegram.py"))["body_transfers"]
        start = "linux: Telegram first sectors bytes=43520\r\n"
        end = "linux: Telegram desktop table pinned bytes=354961776 elapsed_ms=440\r\n"
        verify = "linux: Telegram DMA verification prefix=1353\r\n"
        ahci = "linux: Telegram AHCI body commands=678 paired=676 bytes=354918400\r\n"
        usb = "linux: Telegram USB body commands=5416 bytes=354918400\n"
        detail = ("linux: Telegram body us requests=678 work_calls=676 receive_calls=678 "
                  "elapsed=439950 stream=430000 work=231000 receive=87123 transport=111877\r\n")
        row = parse(start + ahci + detail + verify + end)
        self.assertEqual(row["ahci"]["commands"], 678)
        self.assertEqual(row["body_us"], dict(requests=678, work_calls=676, receive_calls=678,
                                              elapsed=439950, stream=430000, work=231000,
                                              receive=87123, transport=111877, between=9950))
        fallback = (detail.replace("678", "5416").replace("work_calls=676", "work_calls=0")
                    .replace("work=231000", "work=0").replace("111877", "342877"))
        sample = parse((start + usb + fallback + end).replace("\r", ""))
        self.assertEqual(sample["body_us"]["work_calls"], 0)
        self.assertEqual(sample["body_us"]["receive_calls"], 5416)
        self.assertNotIn("body_us", parse(start + usb + end))
        for invalid in (detail, detail + ahci, ahci + detail * 2, ahci + verify + detail,
                        ahci + detail.replace("requests=678", "requests=679"),
                        ahci + detail.replace("requests=678", "requests=0"),
                        ahci + detail.replace("work_calls=676", "work_calls=679"),
                        ahci + detail.replace("work_calls=676", "work_calls=0"),
                        ahci + detail.replace("receive_calls=678", "receive_calls=677"),
                        ahci + detail.replace("111877", "111878"),
                        ahci + detail.replace("439950", "429999"),
                        ahci + detail.replace("439950", "441500"),
                        ahci + detail.replace("231000", "-1"),
                        ahci + detail.replace("87123", str(1 << 64)),
                        ahci + detail.replace(" transport=111877", "")):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                parse(start + invalid + end)
        with self.assertRaises(ValueError):
            parse(start + ahci + end + detail)

    def test_reading_profile_separates_the_desktop_from_reader_and_context_switches(self):
        parse = runpy.run_path(str(ROOT / "elf_telegram.py"))["body_transfers"]
        prefix = ("linux: Telegram first sectors bytes=43520\r\n"
                  "linux: Telegram AHCI body commands=678 paired=676 bytes=354918400\r\n")
        detail = ("linux: Telegram body us requests=678 work_calls=678 receive_calls=678 "
                  "elapsed=150 stream=87 work=70 receive=7 transport=10\r\n")
        draw = ("linux: Telegram reading draw us submitted=2 build=4 render=7 "
                "clean=1 clean_build=1 clean_render=2 quiet=0\r\n")
        gaps = ("linux: Telegram reading gaps us polls=6 draw=19 service=1 network=1 disk=1 "
                "display=2 keyboard=6 pointer=5 poll=9 bridge=7 changes=1 layout=4 idle=4\r\n")
        times = ("linux: Telegram reading launch us=150 turns=5 outside=60 enter=1 inside=88 "
                 "leave=1 max_gap=30\r\n")
        end = ("linux: Telegram DMA verification prefix=1353\r\n"
               "linux: Telegram desktop table pinned bytes=354961776 elapsed_ms=1\r\n")
        profile = draw + gaps + times
        row = parse(prefix + detail + profile + end)
        self.assertEqual(row["reading_us"]["reader"], 1)
        self.assertEqual(row["reading_gaps_us"]["draw"], 19)
        self.assertEqual(row["reading_draw_us"]["submitted"], 2)
        self.assertEqual(row["body_us"]["between"],
                         sum(row["reading_us"][k] for k in ("outside", "enter", "leave", "reader")))
        self.assertNotIn("reading_us", parse(prefix + detail + end))
        # Several requests in one quantum have reader time but no desktop turn.
        zero = ("linux: Telegram reading draw us submitted=0 build=0 render=0 "
                "clean=0 clean_build=0 clean_render=0 quiet=0\n"
                "linux: Telegram reading gaps us polls=0 draw=0 service=0 network=0 disk=0 "
                "display=0 keyboard=0 pointer=0 poll=0 bridge=0 changes=0 layout=0 idle=0\n"
                "linux: Telegram reading launch us=150 turns=0 outside=0 enter=0 inside=150 "
                "leave=0 max_gap=0\n")
        self.assertEqual(parse(prefix + detail + zero + end)["reading_us"]["reader"], 63)
        for bad in (profile, detail + gaps + draw + times, detail + profile * 2,
                    detail + draw + times, detail + profile.replace("draw=19", "draw=20"),
                    detail + profile.replace("us=150 turns", "us=151 turns").replace("inside=88", "inside=89"),
                    detail + profile.replace("inside=88 leave=1", "inside=86 leave=3")):
            with self.assertRaises(ValueError):
                parse(prefix + bad + end)
        with self.assertRaises(ValueError):
            parse(prefix + detail + end + profile)

    def test_process_phases_preserve_the_clock_domain_and_the_last_complete_stage(self):
        phases = runpy.run_path(str(ROOT / "elf_telegram.py"))["process_phases"]
        source = "linux: Telegram desktop table pinned bytes=354961776 elapsed_ms=12137\r\n"
        mapped = "linux: Telegram mapped private root sdk=0 network=offline elapsed_ms=25681\r\n"
        log = source + mapped
        parts = phases(log, 25190, 105445)
        self.assertEqual(parts, dict(to_volume=12137, verify_and_mount=13053,
                                     open_process=491, run_until_frame=79764))
        self.assertEqual(sum(parts.values()), 105445)
        self.assertIsNone(phases(mapped, 25190, 105445))
        self.assertEqual(phases(log.replace("offline", "tcp"), 25681, 25681)["run_until_frame"], 0)
        for text in (source, mapped + source, log + mapped, source + log,
                     log.replace("354961776", "0"), log.replace("25681", "25189")):
            with self.assertRaises(ValueError):
                phases(text, 25190, 105445)
        for bounds in [(12136, 105445), (25682, 105445), (25190, 25680)]:
            with self.assertRaises(ValueError):
                phases(log, *bounds)

    def test_instrumented_launch_needs_visible_output_input_and_exit_in_order(self):
        measure = runpy.run_path(str(ROOT / "qemu-elf.py"))["cold_observations"]
        keys = ("load", "open", "first_read", "first_transfer", "volume", "mapped", "frame",
                "visible", "stable_controls", "input_repaint", "login")
        times = {"launch_to_" + key: i for i, key in enumerate(keys, 1)}
        costs = {"admission_ns": {"request": 12000}, "stop": {"frames": 12}}
        medium = {"first_bytes": 43520, "read_bytes": 355050496}
        self.assertEqual(measure(times, costs, medium), dict(
            admission_ns=12000, visible_ms=8, stable_controls_ms=9, responded_ms=10, login_ms=11))
        early = times | {"launch_to_open": 4.5}
        with self.assertRaises(ValueError):
            measure(early, costs, medium)
        self.assertEqual(measure(early, costs, medium | {"header_before_open": True}),
                         measure(times, costs, medium))
        for bad in (2, 6, float("nan")):
            with self.assertRaises(ValueError):
                measure(times | {"launch_to_first_transfer": bad}, costs, medium)
        for bad in (None, float("nan"), float("inf"), False, 0, 3, 10):
            with self.assertRaises(ValueError):
                measure(times | {"launch_to_visible": bad}, costs, medium)
        for key in times:
            with self.assertRaises(ValueError):
                measure({k: t for k, t in times.items() if k != key}, costs, medium)
        for partial in ({}, {"first_bytes": 43520}, {"read_bytes": 355050496}):
            with self.assertRaises(ValueError):
                measure(times, costs, partial)
        for key in costs:
            with self.assertRaises(ValueError):
                measure(times, {k: v for k, v in costs.items() if k != key}, medium)

    def test_first_header_is_measured_in_serial_order_in_one_or_several_polls(self):
        observe = runpy.run_path(str(ROOT / "elf_telegram.py"))["opening_events"]
        read = "linux: Telegram package read path=/pkg/telegram.ready\n"
        done = "linux: Telegram first sectors bytes=43520\n"
        opened = "desktop: native window opened telegram pid=1\n"
        self.assertEqual(observe("", True), [])
        self.assertEqual(observe(read, True), ["first_read"])
        self.assertEqual(observe(read + done + opened, True), ["first_read", "first_transfer", "open"])
        self.assertEqual(observe(opened + read + done, True), ["open", "first_read", "first_transfer"])
        self.assertEqual(observe(read + done + opened, False), ["first_read", "open"])

    def test_exact_sector_counts_and_read_after_launcher_only(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        verify = module["on_demand"]
        length = 354961776
        sectors = (length + 511) // 512
        for device, path in (("live", "/TELEGRAM.ORB"), ("p", "/pkg/telegram.ready")):
            read = f"linux: Telegram package read path={path} bytes={length}"
            log = "\r\n".join([
                "linux: Telegram launch source registered",
                "desktop: launcher requested telegram", "desktop: load telegram pid=7",
                "linux: Telegram progress visible", read,
                f"linux: Telegram desktop table pinned bytes={length} elapsed_ms=1200",
                "linux: Telegram file check visible", "linux: Telegram verified 100%",
                "linux: Telegram mapped private root sdk=0 network=offline",
            ])
            stats = dict(device=device, before_menu=8192, before_enter=8192,
                         after_read=8192 + sectors * 512 + 3072)
            verify(log, stats)
            self.assertEqual(stats["metadata_bytes"], 3072)
            self.assertEqual(stats["file_bytes"], length)
            sector_line = "linux: Telegram first sectors bytes=43520"
            good = log.replace(read, read + "\r\n" + sector_line)
            observed = stats.copy()
            verify(good, observed)
            self.assertEqual(observed["first_bytes"], 43520)
            compact = good.replace("desktop: launcher requested telegram\r\ndesktop: load telegram pid=7",
                                   "TG1 request\r\nTG1 pid=7 0 0")
            verify(compact, stats.copy())
            with self.assertRaises(ValueError):
                verify(compact.replace("TG1 request", "desktop: launcher requested telegram"), stats.copy())
            for bad in (sector_line + "\n" + log, log + "\n" + sector_line,
                        good.replace("=43520", "=43376"), good.replace("=43520", "=0"),
                        good + "\n" + sector_line):
                with self.assertRaises(ValueError):
                    verify(bad, stats.copy())
            for updates in (dict(before_enter=9216), dict(after_read=8192+512*(sectors-1)),
                            dict(after_read=8192+2*sectors*512),
                            dict(before_enter=length+1024, before_menu=length+1024,
                                 after_read=length+1024+sectors*512)):
                with self.assertRaises(ValueError):
                    verify(log, stats | updates)
            for invalid in (read + "\n" + log, read + "\n" + log.replace(read, ""),
                            "usb: reading TELEGRAM.ORB\n" + log,
                            log.replace(path, "/download"), log.replace("100%", "95%"),
                            log.replace("telegram pid=", "unrelated pid="),
                            log.replace("application", "").replace("progress visible", "broken")):
                with self.assertRaises(ValueError):
                    verify(invalid, stats)

    def test_no_writes_or_ambiguous_devices(self):
        read = runpy.run_path(str(ROOT / "elf_telegram.py"))["read_counts"]

        class Monitor:
            def call(self, cmd):
                assert cmd == "query-blockstats"
                return rows

        counters = dict(rd_bytes=1024, wr_bytes=0, wr_operations=0)
        row = dict(device="live", stats=counters)
        rows = [row]
        self.assertEqual(read(Monitor(), "live"), 1024)
        for rows in ([], [row, row], [dict(row, stats=dict(counters, wr_bytes=512))],
                     [dict(row, stats=dict(counters, wr_operations=1))]):
            with self.assertRaises(ValueError):
                read(Monitor(), "live")
