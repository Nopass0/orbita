"""Independent, offline tests for the terminal's required guest receipts."""
from pathlib import Path
import runpy
import unittest

console = runpy.run_path(str(Path(__file__).with_name("qemu-v8-console.py")))
check = console["check"]
cases = console["CASES"]
client = runpy.run_path(str(Path(__file__).with_name("qemu-v8-client.py")))
receipt = client["receipt"]
MARKER = client["MARKER"]


class Client(unittest.TestCase):
    log = ("desktop: v8 sdk client=5 worker=6 transport=private\n"
           "desktop: v8 direct image entered\n"
           "desktop: v8 reply committed (direct ORBIMG)\n"
           "desktop: v8 first reply pid=6 elapsed_ms=90 ticks=30 yields=7\n"
           "[app] exit ring3 code=0\n")
    status = b"browser exited with code 0"
    expr = b"42\n\n" + status

    def test_require_the_same_worker_for_entry_and_reply(self):
        self.assertEqual(receipt(self.log, "expression", self.expr), dict(
            case="expression", client=5, worker=6, first_reply_ms=90))
        for log in (self.log.replace("pid=6", "pid=7"), self.log.replace("client=5", "client=6"),
                    self.log.replace("code=0", "code=1"), self.log + self.log,
                    self.log.replace("direct image", "other image"), self.log + "FAULT:",
                    self.log.replace("committed", "discarded"), self.log + "V8 terminal"):
            with self.assertRaises(ValueError):
                receipt(log, "expression", self.expr)

    def test_require_real_document_and_inspector_output(self):
        page = b"HTTP 200 http://example.test\n" + MARKER + b"\n" + self.status
        console = b"orbita:devtools/console\nlog  " + MARKER + b"\n" + self.status
        for label, good, wrong in [("console", console, page), ("document", page, console)]:
            receipt(self.log, label, good)
            for bad in (wrong, good[:-1], good.replace(MARKER, b"pending"), self.expr):
                with self.assertRaises(ValueError):
                    receipt(self.log, label, bad)


def record(pid, expr, out, status):
    return (f"native: V8 terminal input_bytes=11 expression={str(expr).lower()} sdk=0 network=offline\n"
            "native: ORBIMG console bytes=52626501 regions=4\n"
            f"native: Linux ring3 pid={pid} calls=500 exit={status} load_ms=9 run_ms=88 peak_threads=1 unknown=0\n"
            f"native: ORBIMG streams stdout={len(out)} stderr={24 if status else 0}\n")


BOOT = ("UEFI entry reached\n"
        "desktop: v8 runtime pinned (direct ORBIMG)\n"
        "desktop: v8 terminal protocol enabled\n")
LOG = BOOT + "".join(record(i + 8, expr, data, status)
                     for i, (_, _, data, status, expr) in enumerate(cases))
OUTPUTS = [row[2] for row in cases]


class Console(unittest.TestCase):
    def test_isolated_processes_and_exception_then_success(self):
        rows = check(LOG, OUTPUTS)
        self.assertEqual(len(rows), len(cases))
        self.assertEqual([r["status"] for r in rows], [0, 0, 0, 1, 0, 0])
        self.assertEqual(check(LOG.replace("\n", "\r\n"), OUTPUTS), rows)

    def test_correct_text_cannot_mask_replay_fallback_or_wrong_syscalls(self):
        for log in [
            BOOT + LOG, LOG.replace("pid=9", "pid=8"), LOG.replace("unknown=0", "unknown=1", 1),
            LOG.replace("expression=true", "expression=false", 1),
            LOG.replace("exit=1", "exit=0"), LOG.replace("console bytes=", "legacy bytes="),
            LOG.replace("streams stdout=", "ignored stdout="), LOG + "desktop: load browser pid=50",
            LOG + "desktop: v8 worker started", LOG.replace("protocol enabled", "missing"),
            LOG.replace("peak_threads=1", "peak_threads=2", 1),
        ]:
            with self.assertRaises(ValueError):
                check(log, OUTPUTS)

    def test_byte_comparison_is_required_alongside_all_launch_records(self):
        for outputs in [OUTPUTS[:-1], [b"45\n", *OUTPUTS[1:]], OUTPUTS + [b""]]:
            with self.assertRaises(ValueError):
                check(LOG, outputs)


if __name__ == "__main__":
    unittest.main()
