"""Validate the serial oracle without confusing test strings with guest execution."""
import ast
from pathlib import Path
import runpy
import unittest

SOURCE = Path(__file__).with_name("check-upstream-std.py")
VERIFY = runpy.run_path(str(SOURCE))["verify"]


def ordered_and_extra():
    body = next(x.body for x in ast.parse(SOURCE.read_text()).body
                if isinstance(x, ast.FunctionDef) and x.name == "verify")
    ordered = next(ast.literal_eval(x.value) for x in body
                   if isinstance(x, ast.Assign) and any(
                       isinstance(y, ast.Name) and y.id == "markers" for y in x.targets))
    other = next(ast.literal_eval(x.iter) for x in body
                 if isinstance(x, ast.For) and isinstance(x.iter, ast.Tuple))
    return ordered, other


class SerialOracle(unittest.TestCase):
    def setUp(self):
        self.ordered, extra = ordered_and_extra()
        self.complete = [*self.ordered, *extra]
        self.boot = "Orbita OS: user vector state "
        self.trial = "[app] upstream std: AVX_STATE_"
        self.complete[self.complete.index(self.boot)] += "avx=false avx2=false xcr0=off"
        self.complete[self.complete.index(self.trial)] += "SKIP"

    @staticmethod
    def line_log(lines):
        return "\n".join(lines) + "\n"

    def test_new_and_existing_markers_are_required(self):
        for new in (
            "env overrides and process cwd", "relative canonicalize", "from PROCESS_START",
            "TcpListener bind", "UdpSocket bind", "socket timeouts, nonblocking and peek",
            "numeric host lookup", "DNS name resolution", "resolv.conf nameserver and lookup_host passed",
            "PROCESS_SPAWN child", "SHA-256", "invalid RNG requests",
        ):
            self.assertEqual(sum(new in marker for marker in self.ordered), 1, new)
        VERIFY(self.line_log(self.complete))

    def test_avx_probe_matches_the_selected_mode(self):
        log = self.line_log(self.complete)
        for avx2 in ("true", "false"):
            enabled = log.replace("avx=false avx2=false xcr0=off", f"avx=true avx2={avx2} xcr0=7")
            VERIFY(enabled.replace("AVX_STATE_SKIP", "AVX_STATE_PASS"))
            with self.assertRaises(ValueError):
                VERIFY(enabled)
        for broken in (log.replace("SKIP", "PASS"), log.replace("xcr0=off", "xcr0=7"),
                       log.replace("avx2=false", "avx2=true"),
                       log.replace(self.trial, "untrusted " + self.trial)):
            with self.assertRaises(ValueError):
                VERIFY(broken)

    def test_guest_rng_agrees_with_the_kernel_source(self):
        seeded = "TLS entropy from virtio-rng PCI"
        missing = "no secure entropy, HTTPS disabled"
        success = "upstream std: kernel RNG and getrandom filled guarded buffers"
        unavailable = "upstream std: secure entropy unavailable, both providers refused"
        for source, expected, wrong in [(seeded, success, unavailable), (missing, unavailable, success)]:
            VERIFY(self.line_log([source, expected, *self.complete]))
            for responses in ([], [wrong], [expected, wrong]):
                with self.subTest(source=source, replies=responses), self.assertRaises(ValueError):
                    VERIFY(self.line_log([source, *responses, *self.complete]))

    def test_missing_or_repeated_marker_is_rejected(self):
        for i, marker in enumerate(self.complete):
            with self.subTest(marker=marker, case="missing"), self.assertRaises(ValueError):
                VERIFY(self.line_log(self.complete[:i] + self.complete[i + 1:]))
            with self.subTest(marker=marker, case="duplicated"), self.assertRaises(ValueError):
                VERIFY(self.line_log(self.complete + [marker]))

    def test_old_dns_text_does_not_replace_the_configured_resolver_probe(self):
        configured = "upstream std: resolv.conf nameserver and lookup_host passed"
        old = "upstream std: DNS via lookup_host"
        self.assertIn(configured, self.complete)
        before = [old if line == configured else line for line in self.complete]
        with self.assertRaises(ValueError):
            VERIFY(self.line_log(before))

    def test_reordered_core_sections_are_rejected(self):
        for i in range(len(self.ordered) - 1):
            samples = self.complete.copy()
            samples[i], samples[i + 1] = samples[i + 1], samples[i]
            with self.subTest(marker=self.ordered[i]), self.assertRaises(ValueError):
                VERIFY(self.line_log(samples))

    def test_legacy_execution_or_panic_is_rejected(self):
        for marker in ("PANIC: sample", "[panic] sample", "autorun std-demo exit=0"):
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                VERIFY(self.line_log([*self.complete, marker]))


if __name__ == "__main__":
    unittest.main()
