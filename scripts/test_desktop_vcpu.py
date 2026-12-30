import json
import unittest
from unittest.mock import Mock, patch

import desktop_vcpu as cpu


def row(mode, halted, flags="00000202"):
    return (f"private address 0xfeed\r\nRFL={flags} [-------] CPL={mode} II=0 A20=1 SMM=0 HLT={halted}\r\n"
            "private diagnostic")


def counters(**fields):
    return [dict(provider="kvm", stats=[dict(name=k, value=v) for k, v in fields.items()])]


class TimeoutCpu(unittest.TestCase):
    def test_extract_only_privilege_halt_and_interrupt_enable(self):
        for mode, expected in ((0, "kernel"), (1, "other"), (2, "other"), (3, "user")):
            for halt in (0, 1):
                for bits, enabled in (("00000202", True), ("0000000000000002", False)):
                    text = row(mode, halt, bits)
                    for source in (text, text.replace("RFL", "EFL")):
                        self.assertEqual(cpu.flags(source), dict(mode=expected, halted=bool(halt), interrupts=enabled))
        valid = row(0, 0)
        for text in (valid+valid, None, [], "private", row(4, 0), row(0, 2), row(0, "11"),
                     row(0, 0, "0"), valid.replace("CPL", "CPLX"), valid.replace("CPL", "\nCPL")):
            with self.assertRaisesRegex(ValueError, "^unrecognized CPU flags$"):
                cpu.flags(text)

    def test_snapshot_does_not_suspend_or_resume_and_never_publishes_registers(self):
        qmp = Mock()
        qmp.call.side_effect = [
            {"enabled": True}, {"running": True}, row(0, 0),
            counters(exits=7, irq_injections=0), counters(exits=9, irq_injections=1),
            {"running": True}, row(3, 0),
            counters(exits=11), counters(exits=11),
            {"running": False}, row(0, 1, "00000002"),
        ]
        with patch.object(cpu.time, "monotonic_ns", side_effect=(1, 21, 35, 58)), patch.object(cpu.time, "sleep"):
            result = cpu.sample(qmp)
        self.assertEqual([s["mode"] for s in result["states"]], ["kernel", "user", "kernel"])
        self.assertEqual(result["states"][-1],
                         dict(mode="kernel", running=False, halted=True, interrupts=False))
        self.assertEqual(result["intervals"], [
            dict(elapsed_ns=20, kvm_delta=dict(exits=2, irq_injections=1), counter_error=False),
            dict(elapsed_ns=23, kvm_delta=dict(exits=0), counter_error=False)])
        for token in ("private", "0xfeed", "RFL", "00000202"):
            self.assertNotIn(token, json.dumps(result))
        for call in qmp.call.call_args_list:
            self.assertIn(call.args[0], ("query-status", "query-kvm", "human-monitor-command", "query-stats"))
            if call.args[0] == "human-monitor-command":
                self.assertEqual(call.kwargs, {"command-line": "info registers", "cpu-index": 0})
            if call.args[0] == "query-stats":
                self.assertEqual(call.kwargs, dict(target="vcpu", providers=[dict(provider="kvm", names=list(cpu.COUNTERS))]))

    def test_absent_or_refused_statistics_are_distinct_from_no_progress(self):
        for replies, failed in (([[], []], False), ([RuntimeError("private")], True),
                                ([counters(exits=3), RuntimeError("private")], True)):
            qmp = Mock()
            qmp.call.side_effect = replies
            with patch.object(cpu.time, "sleep"):
                report = cpu._interval(qmp, True)
            self.assertIsNone(report["kvm_delta"])
            self.assertIs(report["counter_error"], failed)
            self.assertNotIn("private", str(report))

    def test_invalid_statistics_cannot_reach_the_report(self):
        for rows in (None, [{}], counters(exits=True), counters(exits=-1), counters(exits=1 << 64),
                     counters(private=1), counters(exits=2)*2, [{"provider": "kvm", "stats": None}],
                     [{"provider": "kvm", "stats": [dict(name="exits", value=1)]*2}]):
            with self.assertRaises(ValueError):
                cpu._counters(Mock(call=Mock(return_value=rows)))
        for second in ([], counters(exits=1), counters(halt_exits=3)):
            qmp = Mock()
            qmp.call.side_effect = [counters(exits=2), second]
            with patch.object(cpu.time, "sleep"), self.assertRaises(ValueError):
                cpu._interval(qmp, True)
