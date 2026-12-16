"""Prove time and line limits without allocating or booting a guest."""

import subprocess
import sys
import time
import unittest

from vm_qmp import VmQmp


GOOD = '''
import json, sys, time
sys.stdout.write('{"QMP": {}}\\r\\n'); sys.stdout.flush()
for line in sys.stdin:
    request = json.loads(line)
    seq = request["id"]
    if seq == 1:
        print(json.dumps({"id": seq, "return": {}}), flush=True)
        continue
'''


class MonitorTransport(unittest.TestCase):
    def start(self, source):
        child = subprocess.Popen([sys.executable, "-u", "-c", source],
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE)

        def cleanup():
            child.kill()
            child.wait(timeout=2)
            child.stdin.close()
            child.stdout.close()

        self.addCleanup(cleanup)
        return child

    def test_partial_and_coalesced_lines_ignore_unrelated_events(self):
        child = self.start(GOOD + '''
    sys.stdout.write('{"event": "TICK"}\\n{"id": ')
    sys.stdout.flush()
    time.sleep(.01)
    print(str(seq) + ', "return": {"running": true}}', flush=True)
''')
        monitor = VmQmp(child.stdout, child.stdin, timeout=1)
        self.assertEqual(monitor.call("query-status"), {"running": True})
        self.assertEqual(monitor.call("query-status"), {"running": True})

    def test_silent_greeting_and_partial_reply_do_not_hang(self):
        child = self.start("import time; time.sleep(10)")
        start = time.monotonic()
        with self.assertRaises(TimeoutError):
            VmQmp(child.stdout, child.stdin, timeout=.25)
        self.assertLess(time.monotonic() - start, 2)
        child = self.start(GOOD + '''
    sys.stdout.write('{"id": '); sys.stdout.flush(); time.sleep(10)
''')
        monitor = VmQmp(child.stdout, child.stdin, timeout=.25)
        with self.assertRaises(TimeoutError):
            monitor.call("query-status")

    def test_continuous_events_do_not_restart_the_deadline(self):
        child = self.start(GOOD + '''
    while True:
        print('{"event": "TICK"}', flush=True)
        time.sleep(.01)
''')
        monitor = VmQmp(child.stdout, child.stdin, timeout=.25)
        start = time.monotonic()
        with self.assertRaises(TimeoutError):
            monitor.call("query-status")
        self.assertLess(time.monotonic() - start, 2)

    def test_eof_and_oversized_reply_are_failures(self):
        for source, error in [("pass", RuntimeError), ("print('x'*70000)", ValueError)]:
            with self.subTest(source=source):
                child = self.start(source)
                with self.assertRaises(error):
                    VmQmp(child.stdout, child.stdin, timeout=1)

    def test_greeting_requires_an_object(self):
        child = self.start("print('{\"QMP\":null}', flush=True)")
        with self.assertRaisesRegex(RuntimeError, "QMP greeting"):
            VmQmp(child.stdout, child.stdin, timeout=1)

    def test_invalid_correlated_envelopes_are_rejected(self):
        for fields in ({}, {"return": None, "error": {}},
                       {"event": "TICK", "return": {}}, {"error": []},
                       {"error": {"class": "GenericError"}}):
            with self.subTest(fields=fields):
                child = self.start(GOOD + f"""
    print(json.dumps(dict(id=seq, **{fields!r})), flush=True)
""")
                monitor = VmQmp(child.stdout, child.stdin, timeout=1)
                with self.assertRaisesRegex(ValueError, "envelope"):
                    monitor.call("query-status")

    def test_structured_error(self):
        child = self.start(GOOD + """
    print(json.dumps({"id": seq, "error": {"class": "CommandNotFound", "desc": "unknown"}}), flush=True)
""")
        monitor = VmQmp(child.stdout, child.stdin, timeout=1)
        with self.assertRaisesRegex(RuntimeError, "^missing: CommandNotFound: unknown$"):
            monitor.call("missing")

    def test_null_success_is_not_an_absent_result(self):
        child = self.start(GOOD + """
    print(json.dumps({"id": seq, "return": None}), flush=True)
""")
        monitor = VmQmp(child.stdout, child.stdin, timeout=1)
        self.assertIsNone(monitor.call("query-status"))


if __name__ == "__main__":
    unittest.main()
