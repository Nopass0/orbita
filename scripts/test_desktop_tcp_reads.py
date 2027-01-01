"""Whole-device reads and source-level commands can have different counts."""
import argparse
import json
from pathlib import Path
import unittest
from unittest.mock import Mock, patch

import desktop_tcp_pairs as series
import desktop_tcp_reads as requests
import gui_fixture
import test_desktop_tcp_pairs as fixtures


def read(lba, count):
    return f"scsi_disk_dma_command_READ Read (sector {lba}, count {count})\n".encode()


class Requests(unittest.TestCase):
    allocation = dict(first_data_lba=3872, sectors_per_cluster=8, program=[12547, 80719])
    start = 3872+(12547-2)*8
    end = 3872+(80720-2)*8

    def test_archive_plan_checks_every_lba_and_exact_tail_without_widening_other_reads(self):
        allocation = dict(self.allocation, archive=[7, 12546])
        begin = 3872 + (7-2)*8
        sectors = self.start - begin
        self.assertEqual(sectors, 100320)
        host = read(2048, 8) + read(self.start, 512)
        for width, count in ((128, 784), (512, 196)):
            plan = sectors*512, width
            rows = [read(begin+i, min(width, sectors-i)) for i in range(0, sectors, width)]
            trace = rows[0] + host + b"".join(rows[1:])
            total = (sectors+520)*512
            values = requests.collect(trace, allocation, total, archive=plan)
            self.assertEqual(values["archive_commands"], count)
            self.assertEqual(values["program_commands"], 1)
            self.assertEqual(values["archive_bytes"], sectors*512)
            self.assertEqual(values["commands"], count+2)
            checked = requests.checked(values, total, allow_quad=True, archive=plan)
            self.assertEqual(checked["scsi_archive_commands"], count)
            for wrong in (None, (sectors*512, 640-width)):
                with self.assertRaises(ValueError):
                    requests.checked(values, total, allow_quad=True, archive=wrong)
            for bad in (rows[1] + rows[0] + b"".join(rows[2:]), rows[0] + b"".join(rows),
                        read(begin-8, 16) + b"".join(rows), b"".join(rows[:-1]),
                        b"".join(rows[:-1]) + read(begin + width*(count-1), width),
                        read(2048, 512) + b"".join(rows)):
                with self.assertRaisesRegex(ValueError, "archive|large request"):
                    requests.collect(bad + host, allocation, total, archive=plan)
            with self.assertRaises(ValueError):
                requests.collect(trace, dict(allocation, archive=[7, 12547]), total, archive=plan)
            with self.assertRaises(ValueError):
                requests.checked(values | dict(commands=count), total, allow_quad=True, archive=plan)

    def test_counts_scsi_not_backend_requests_and_omits_addresses(self):
        data = (read(2048, 16) + read(self.start, 512) + read(self.start+512, 256)
                + read(self.end-128, 128) + read(self.start, 8) + read(self.start-8, 16))
        total = 936*512
        values = requests.collect(data, self.allocation, total)
        self.assertEqual(values, dict(commands=6, program_commands=4, program_bytes=904*512,
                                      program_256k=1, program_128k=1, program_64k=1, program_512k=0))
        checked = requests.checked(values, total, allow_quad=True)
        self.assertEqual(checked["scsi_program_bytes"], 904*512)
        for change in (dict(commands=True), dict(program_bytes=1), dict(program_bytes=total),
                       dict(program_128k=2), dict(program_commands=7), dict(lba=1000), dict(program_64k=-1)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                requests.checked(values | change, total, allow_quad=True)
        with self.assertRaises(ValueError):
            requests.checked(values, total, allow_quad=False)
        with self.assertRaises(ValueError):
            requests.collect(data, self.allocation, total - 512)

    def test_wide_commands_stay_within_the_program_and_require_a_separate_grant(self):
        total = 512 << 10
        for lba in (self.start, self.end - 1024):
            values = requests.collect(read(lba, 1024), self.allocation, total)
            self.assertEqual(values["program_512k"], 1)
            self.assertEqual(values["program_commands"], 1)
            requests.checked(values, total, allow_quad=True, allow_wide=True)
            for quad, wide in [(False, False), (True, False), (False, True)]:
                with self.assertRaises(ValueError):
                    requests.checked(values, total, allow_quad=quad, allow_wide=wide)
        for lba, count in [(2048, 1024), (self.start - 1, 1024), (self.end - 1023, 1024),
                           (self.start, 1023), (self.start, 1025), (self.start, 768)]:
            with self.assertRaises(ValueError):
                requests.collect(read(lba, count), self.allocation, count*512)

    def test_wide_comparison_rejects_the_wrong_command_width_in_either_kernel(self):
        case = fixtures.Pairs()
        case.setUp()
        self.addCleanup(case.doCleanups)
        case.check_full_smp(series.WIDE)
        paths = {}
        profiles = {}
        for name, policy, online in series.schedule(series.WIDE):
            if online:
                path = case.root / name / "results.json"
                report = json.loads(path.read_text())
                count = 1120 if policy == "cache" else 560
                profiles[policy] = report["runs"][0]["scsi"] = dict(
                    commands=count + 1600, program_commands=count, program_bytes=280 << 20,
                    program_64k=0, program_128k=0, program_256k=count if policy == "cache" else 0,
                    program_512k=count if policy == "wide" else 0)
                path.write_text(json.dumps(report))
                paths[policy] = path

        def compare():
            return series.summary(case.root, case.hashes, series.WIDE, scsi=True)

        result = compare()
        self.assertEqual(result["paired_median"]["scsi_program_commands"], -560)
        self.assertEqual(result["paired_median"]["program_bytes_above_file_size"], 0)
        for policy, other in (("wide", "cache"), ("cache", "wide")):
            path = paths[policy]
            saved = path.read_text()
            report = json.loads(saved)
            report["runs"][0]["scsi"] = profiles[other]
            path.write_text(json.dumps(report))
            with self.assertRaises(ValueError):
                compare()
            path.write_text(saved)

    def test_truncation_invalid_sizes_and_extent_violations(self):
        for data, sectors in ((b"", 0), (read(self.start, 512)[:-1], 512), (read(self.start, 511), 511),
                              (read(self.start-1, 512), 512), (read(self.end-511, 512), 512),
                              (read(2047, 1), 1), (read(2048+448*2048, 1), 1), (read(self.start, 0), 0),
                              (read(self.start, 8) + b"bad\n", 8)):
            with self.subTest(data=data[:64]), self.assertRaises(ValueError):
                requests.collect(data, self.allocation, sectors*512)
        with patch.object(requests.trace, "MAX_COMMANDS", 1), self.assertRaises(ValueError):
            requests.collect(read(self.start, 1)*2, self.allocation, 1024)

    def test_trace_is_only_enabled_for_the_local_smp_fixture(self):
        ok = dict(usb_tcp=True, usb_boot=True, cpus=2, usb_tcp_reads=True)
        args = argparse.Namespace(cpu_accelerator="kvm", pkg=Mock())
        for change in (dict(usb_tcp=False), dict(usb_boot=False), dict(cpus=1), dict(usb_tcp_reads=1),
                       dict(record_usb=True), dict(tool_internet=True), dict(telegram_internet=True),
                       dict(network=True), dict(usb_read_proof=True)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                gui_fixture.run(args, Mock(), **(ok | change))
        args.cpu_accelerator = "tcg"
        with self.assertRaises(ValueError):
            gui_fixture.run(args, Mock(), **ok)
        options = argparse.Namespace(out=Path("cold"))
        with patch.object(series.tcp, "run") as run:
            series.boot(options, "efi", "a"*64, "first-quad", True, cpus=2, scsi=True)
            self.assertIs(run.call_args.kwargs["usb_tcp_reads"], True)

    def test_cache_measures_surplus_on_the_program_extent_and_rejects_partial_scans(self):
        case = fixtures.Pairs()
        case.setUp()
        self.addCleanup(case.doCleanups)
        case.check_full_smp(series.CACHE)
        for name, policy, online in series.schedule(series.CACHE):
            if online:
                path = case.root / name / "results.json"
                report = json.loads(path.read_text())
                count = 1408 if policy == "quad" else 1066
                report["runs"][0]["scsi"] = dict(
                    commands=count+1600, program_commands=count, program_bytes=count << 18,
                    program_64k=0, program_128k=0, program_256k=count)
                path.write_text(json.dumps(report))
        result = series.summary(case.root, case.hashes, series.CACHE, scsi=True)
        self.assertEqual(result["paired_median"]["program_bytes_above_file_size"], -342 << 18)
        self.assertEqual(result["paired_median"]["reopen_read_bytes"], 0)
        report["runs"][0]["scsi"].update(commands=2650, program_commands=1050,
                                          program_256k=1050, program_bytes=1050 << 18)
        path.write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "incomplete cold program read"):
            series.summary(case.root, case.hashes, series.CACHE, scsi=True)

    def test_cpu_comparison_requires_256k_commands_in_both_images(self):
        case = fixtures.Pairs()
        case.setUp()
        self.addCleanup(case.doCleanups)
        case.check_full_smp(series.QUAD_CPU)
        paths = {}
        for name, policy, online in series.schedule(series.QUAD_CPU):
            if not online:
                continue
            path = case.root / name / "results.json"
            report = json.loads(path.read_text())
            report["runs"][0]["scsi"] = dict(
                commands=2576, program_commands=1024, program_bytes=256 << 20,
                program_64k=0, program_128k=0, program_256k=1024)
            path.write_text(json.dumps(report))
            paths[policy] = path

        def compare():
            return series.summary(case.root, case.hashes, series.QUAD_CPU, scsi=True)

        self.assertEqual(compare()["paired_median"]["scsi_program_256k"], 0)
        for path in paths.values():
            saved = path.read_text()
            report = json.loads(saved)
            report["runs"][0]["scsi"].update(commands=3600, program_commands=2048,
                                              program_128k=2048, program_256k=0)
            path.write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, "256 KiB"):
                compare()
            path.write_text(saved)

    def test_all_three_pairs_include_separate_complete_command_records(self):
        case = fixtures.Pairs()
        case.setUp()
        self.addCleanup(case.doCleanups)
        case.check_full_smp(series.QUAD_SMP)

        def compare():
            return series.summary(case.root, case.hashes, series.QUAD_SMP, scsi=True)

        with self.assertRaises(ValueError):
            compare()
        for name, policy, online in series.schedule(series.QUAD_SMP):
            if not online:
                continue
            path = case.root / name / "results.json"
            report = json.loads(path.read_text())
            quad = policy == "quad"
            count = 1024 if quad else 2048
            report["runs"][0]["scsi"] = dict(
                commands=count+1552, program_commands=count, program_bytes=256 << 20,
                program_64k=0, program_128k=0 if quad else count, program_256k=count if quad else 0)
            path.write_text(json.dumps(report))
        result = compare()
        self.assertEqual(result["paired_median"]["scsi_commands"], -1024)
        self.assertEqual(result["paired_median"]["read_operations"], 0)
        report["runs"][1]["scsi"] = report["runs"][0]["scsi"]
        path.write_text(json.dumps(report))
        with self.assertRaises(ValueError):
            compare()
