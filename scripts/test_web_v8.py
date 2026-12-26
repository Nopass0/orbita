"""The V8 proof needs a real worker and a real page transition."""
import unittest

from web_v8 import COMMITTED, FAILED, FIRST, PINNED, ROUTE, SECOND, STARTED, evidence


class V8Tab(unittest.TestCase):
    def test_reject_fallback_or_interrupted_process(self):
        seen = [ROUTE, "/vue.js", "/counter.js", FIRST, SECOND]
        log = "\n".join(("UEFI entry reached", PINNED, STARTED, COMMITTED))
        evidence(log, seen)
        for invalid in (log.replace(PINNED, ""), log.replace(STARTED, ""),
                        log.replace(COMMITTED, ""),
                        log + FAILED, log + STARTED, log + "UEFI entry reached",
                        "UEFI entry reached\n" + COMMITTED + "\n" + STARTED):
            with self.assertRaises(RuntimeError):
                evidence(invalid, seen)

    def test_reject_static_or_unexpected_loads(self):
        first = [ROUTE, "/counter.js", "/vue.js"]
        log = "\n".join(("UEFI entry reached", PINNED, STARTED, COMMITTED))
        evidence(log, first + [FIRST, SECOND])
        for tail in ([], [SECOND], [FIRST, FIRST], [SECOND, FIRST], [FIRST, SECOND, "/other"]):
            with self.assertRaises(RuntimeError):
                evidence(log, first + tail)


if __name__ == "__main__":
    unittest.main()
