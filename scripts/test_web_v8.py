"""The V8 proof needs a real worker and a real page transition."""
from http.client import HTTPConnection
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import web_v8_async as parser_async
from web_v8 import MODULE_PATHS, MODULES_PINNED, graph, message_source
from web_v8 import ARTICLE, COMMITTED, FAILED, FIRST, PINNED, ROUTE, SECOND, STARTED, direct_evidence, evidence, large_source, timings


class V8Async(unittest.TestCase):
    def test_async_cli_needs_no_vue_file_and_uses_the_fixed_loopback_port(self):
        script = str(Path(__file__).with_name("qemu-web.py"))
        args = [script, "--out", "unused", "--verifier", script, "--v8-async"]
        with patch("gui_fixture.run") as run, patch("http.server.ThreadingHTTPServer") as http, \
                patch("sys.argv", args):
            runpy.run_path(script)["main"]()
        http.assert_called_once_with(("127.0.0.1", 18167), parser_async.AsyncSite)
        server = http.return_value.__enter__.return_value
        self.assertTrue(server.v8 and server.v8_async)
        self.assertEqual(set(server.sources), {"/async", *parser_async.SCRIPTS, *parser_async.RECEIPTS})
        self.assertFalse(server.unlocked.is_set())
        self.assertEqual(run.call_args.kwargs["cpus"], 2)
        self.assertEqual(run.call_args.kwargs["memory_mib"], 3072)

    def test_slow_http_body_requires_an_unlock_from_the_fixed_origin(self):
        host = parser_async.BASE.removeprefix("http://")
        with ThreadingHTTPServer(("127.0.0.1", 0), parser_async.AsyncSite) as server:
            server.sources = parser_async.sources(Path(__file__).parent / "fixtures/web")
            server.unlocked = threading.Event()
            server.v8_times, server.seen = {}, []
            worker = threading.Thread(target=server.serve_forever, args=(0.01,))
            worker.start()

            def request(path, method="GET", origin=host, status=200):
                conn = HTTPConnection(*server.server_address, timeout=5)
                self.addCleanup(conn.close)
                conn.request(method, path, headers={"Host": origin})
                reply = conn.getresponse()
                self.assertEqual(reply.status, status)
                return reply

            try:
                with patch.object(parser_async.AsyncSite, "log_message"):
                    slow = request("/slow.js")
                    self.assertEqual(slow.read(1), b" ")
                    self.assertEqual(request("/interactive").read(), server.sources["/interactive"][1])
                    request("/unlock", method="POST", status=400).read()
                    request("/unlock", origin="example.test", status=400).read()
                    request("/other", status=404).read()
                    self.assertFalse(server.unlocked.is_set())
                    self.assertFalse(hasattr(server, "released"))
                    self.assertEqual(request("/unlock").read(), b"ok")
                    self.assertEqual(b" " + slow.read(), server.sources["/slow.js"][1])
                    self.assertLessEqual(server.v8_times["/unlock"], server.released)
                    self.assertEqual(server.seen, ["/slow.js", "/interactive", "rejected request",
                                                   "rejected request", "/other", "/unlock"])
            finally:
                server.unlocked.set()
                server.shutdown()
                worker.join(timeout=5)

    def test_each_receipt_needs_the_right_script_gesture_and_direct_process(self):
        log = "\n".join(["UEFI entry reached", PINNED + " (direct ORBIMG)", STARTED,
                         "desktop: v8 direct image entered", COMMITTED + " (direct ORBIMG)"])
        seen = ["/async", "/slow.js", "/defer.js", "/classic.js",
                "/interactive", "/ready", "/unlock", "/complete", "/saved"]
        times = {path: i * 1_000_000 for i, path in enumerate(seen)}
        gestures = (5_500_000, 6_500_000, 7_500_000)
        self.assertEqual(parser_async.evidence(log, seen, times, *gestures), (4, 5, .5, .5, .5))
        for bad in (seen[1:], seen[:2] + seen[3:], seen + ["/other"], seen + ["/unlock"],
                    seen[:5] + ["/unlock", "/ready"] + seen[7:], seen[:-1]):
            with self.subTest(seen=bad), self.assertRaises(RuntimeError):
                parser_async.evidence(log, bad, times, *gestures)
        for click, release, save in ((4, 6.5, 7.5), (6.1, 6.5, 7.5), (5.5, 5.9, 7.5),
                                     (5.5, 7.1, 7.5), (5.5, 6.5, 6.9), (5.5, 6.5, 8.1)):
            with self.subTest(times=(click, release, save)), self.assertRaises(RuntimeError):
                parser_async.evidence(log, seen, times, click * 1e6, release * 1e6, save * 1e6)
        for invalid in (log + STARTED, log + FAILED, log.replace(" (direct ORBIMG)", "")):
            with self.assertRaises(RuntimeError):
                parser_async.evidence(invalid, seen, times, *gestures)


class V8Tab(unittest.TestCase):
    def test_shared_pages_survive_the_first_owner_and_are_retired_once(self):
        from web_v8 import shared_evidence

        def worker(kind, pid, before, after):
            return [
                f"web-online: v8 memory {before} 106954752 1", STARTED,
                f"desktop: v8 {kind} pages=12695", "desktop: v8 direct image entered",
                COMMITTED + " (direct ORBIMG)",
                f"desktop: v8 first reply pid={pid} elapsed_ms=55 ticks=7 yields=3",
                f"desktop: v8 resources pid={pid} frames={after} heap=98566144",
            ]

        boot = ["UEFI entry reached", "#PF page fault", PINNED + " (direct ORBIMG)"]
        rows = (boot + worker("published", 8, 200000, 183000)
                + worker("reused", 9, 183000, 178700))
        stop = FAILED + " exit=125"
        retired = "desktop: v8 retired pages=12695"
        valid = "\r\n".join(rows + [stop, stop, retired])
        self.assertEqual(shared_evidence(valid), (12695, [17000, 4300]))
        self.assertEqual(shared_evidence("\n".join(rows + [stop, retired, stop])),
                         (12695, [17000, 4300]))
        for bad in (valid.replace("reused", "published"), valid.replace("pid=9", "pid=8"),
                    valid.replace("reused pages=12695", "reused pages=12000"),
                    valid.replace("frames=178700", "frames=166000"),
                    valid.replace("frames=183000", "frames=199998"),
                    valid.replace("reused pages=12695", "reused pages=0"),
                    valid.replace(retired, ""), valid + "\n" + retired,
                    valid + "\npaging: rejected unowned frame",
                    valid + "\n#PF page fault",
                    "\n".join(rows + [retired, stop, stop])):
            with self.subTest(log=bad), self.assertRaises(RuntimeError):
                shared_evidence(bad)

    def test_only_the_async_message_receiver_can_acknowledge_either_render(self):
        receipt = b'fetch("/v8/" + value);'
        code = message_source(b"begin(); " + receipt + b" end();")
        self.assertTrue(code.startswith(b"begin();") and code.endswith(b"end();"))
        self.assertEqual(code.count(receipt), 1)
        self.assertLess(code.index(b'addEventListener("message"'), code.index(receipt))
        self.assertLess(code.index(receipt), code.index(b"once: true"))
        self.assertLess(code.index(b":18168"), code.index(b"top.postMessage"))
        self.assertLess(code.index(b"top.postMessage"), code.index(b"packet.value = "))
        self.assertLess(code.index(b"packet.value = "), code.index(b"ready = true"))
        for bad in (b"", receipt + receipt):
            with self.assertRaises(ValueError):
                message_source(bad)

    def test_inspector_requires_paired_stops_on_the_second_native_document(self):
        from web_v8 import INSPECTOR, PAUSE, CONTINUE, inspector_evidence
        boot = "UEFI entry reached\n" + PINNED + " (direct ORBIMG)\n" + INSPECTOR + "\n"
        doc = STARTED + "\ndesktop: v8 direct image entered\n" + COMMITTED + " (direct ORBIMG)\n"
        cycle = PAUSE + "\n" + CONTINUE + "\n"
        log = boot + doc * 2 + cycle * 2
        inspector_evidence(log, 2)
        cancelled = FAILED + " exit=125\n"
        inspector_evidence(boot + doc + cancelled + doc + cycle * 2, 2)
        for malformed in (boot + doc + cycle * 2, boot + doc + cycle + doc + cycle,
                          log.replace(INSPECTOR, ""), log.replace(CONTINUE, ""),
                          log.replace(PAUSE, "", 1), log + cycle, log + cancelled,
                          boot + doc + cancelled * 2 + doc + cycle * 2,
                          boot + doc + cancelled.replace("125", "1") + doc + cycle * 2):
            with self.assertRaises(RuntimeError):
                inspector_evidence(malformed, 2)

    def test_depth_actions_must_be_delivered_during_their_matching_stop(self):
        from web_v8 import INSPECTOR, STEPPING, PAUSE, CONTINUE, INTO, OUT, depth_evidence
        boot = "UEFI entry reached\n" + PINNED + " (direct ORBIMG)\n" + INSPECTOR + "\n"
        doc = STARTED + "\ndesktop: v8 direct image entered\n" + COMMITTED + " (direct ORBIMG)\n"
        events = [PAUSE, INTO, CONTINUE, PAUSE, INTO, CONTINUE, PAUSE, OUT, CONTINUE, PAUSE, CONTINUE]
        log = boot + STEPPING + "\n" + doc * 2 + "\n".join(events) + "\n"
        depth_evidence(log)
        for malformed in (log.replace(STEPPING, ""), log.replace(OUT, ""), log + OUT,
                          log.replace(INTO, OUT, 1), log.replace(OUT, INTO),
                          log.replace(PAUSE + "\n" + INTO, INTO + "\n" + PAUSE, 1)):
            with self.assertRaises(RuntimeError):
                depth_evidence(malformed)

    def test_module_graph_evidence_needs_the_capability_and_exactly_one_load_per_url(self):
        page, entry, files = graph(b'/* Orbita  /  V8 */')
        self.assertIn(b'type="importmap"', page)
        self.assertIn(b'type="module"', page)
        self.assertIn(b'await import(', entry)
        self.assertIn(b'ES Modules', entry)
        self.assertEqual(len(files), len(MODULE_PATHS))
        prefix = [ARTICLE, "/vue.js", "/counter.js"]
        seen = [*prefix, *MODULE_PATHS, FIRST, SECOND]
        log = "\n".join(("UEFI entry reached", PINNED, MODULES_PINNED, STARTED, COMMITTED))
        evidence(log, seen, ARTICLE, True)
        for invalid in ([*prefix, FIRST, SECOND],
                        [*prefix, *MODULE_PATHS, MODULE_PATHS[0], FIRST, SECOND],
                        [*prefix, *MODULE_PATHS, "/private", FIRST, SECOND],
                        [*prefix, *reversed(MODULE_PATHS), FIRST, SECOND]):
            with self.assertRaises(RuntimeError):
                evidence(log, invalid, ARTICLE, True)
        with self.assertRaises(RuntimeError):
            evidence(log.replace(MODULES_PINNED, ""), seen, ARTICLE, True)

    def test_each_native_tab_must_start_its_own_direct_process_in_order(self):
        boot = "UEFI entry reached\n" + PINNED + " (direct ORBIMG)\n"
        doc = STARTED + "\ndesktop: v8 direct image entered\n" + COMMITTED + " (direct ORBIMG)\n"
        direct_evidence(boot + doc, 1)
        direct_evidence(boot + doc + doc, 2)
        for log in (boot + doc, boot + doc + doc + FAILED, boot + doc + doc + "PANIC",
                    boot + 2 * doc + "native: unsupported syscall nr=96",
                    boot + doc + doc.replace("(direct ORBIMG)", ""),
                    boot + doc + doc.replace(STARTED, "") + STARTED):
            with self.assertRaises(RuntimeError):
                direct_evidence(log, 2)

    def test_worker_timer_counts_belong_to_distinct_documents(self):
        boot = "UEFI entry reached\n" + PINNED + " (direct ORBIMG)\n"
        doc = STARTED + "\ndesktop: v8 direct image entered\n" + COMMITTED + " (direct ORBIMG)\n"
        a = "desktop: v8 first reply pid=5 elapsed_ms=233 ticks=18 yields=4\r\n"
        b = "desktop: v8 first reply pid=6 elapsed_ms=0 ticks=0 yields=0\n"
        direct_evidence(boot + doc + a + doc + b, 2)
        for log in (doc + a + doc, doc + doc + a + b, doc + a + doc + a,
                    doc + a + doc + b + b, doc + a + doc + b.replace("pid=6", "pid=0"),
                    doc + a + doc + b.replace("yields=0", "yields=1"),
                    doc + a + doc + b.replace("ticks=0", "ticks=bad")):
            with self.assertRaises(RuntimeError):
                direct_evidence(boot + log, 2)

    def test_stop_ends_polling_before_the_page_timeout(self):
        wait_for = runpy.run_path(str(Path(__file__).with_name("qemu-web.py")))["wait_for"]
        server = SimpleNamespace(seen=[ROUTE], v8=True)
        serial = SimpleNamespace(read_text=lambda **_: FAILED + " exit=125")
        with self.assertRaisesRegex(RuntimeError, "V8 worker stopped"):
            wait_for(server, FIRST, serial, timeout=1)

    def test_survivor_wait_accepts_only_the_acknowledged_cancellation(self):
        wait_for = runpy.run_path(str(Path(__file__).with_name("qemu-web.py")))["wait_for"]
        server = SimpleNamespace(seen=[FIRST, SECOND, FIRST], v8=True)
        cancelled = FAILED + " exit=125\r\n"

        def reply(**_):
            server.seen.append(SECOND)
            return "UEFI entry reached\n" + cancelled

        wait_for(server, SECOND, SimpleNamespace(read_text=reply), timeout=1, count=2, closed_v8=1)
        for log in ("", cancelled * 2, cancelled.replace("125", "0"),
                    cancelled.replace("125", "1250"), cancelled + FAILED + " exit=1"):
            with self.subTest(log=log), self.assertRaisesRegex(RuntimeError, "V8 worker stopped"):
                serial = SimpleNamespace(read_text=lambda **_: log)
                wait_for(server, SECOND, serial, timeout=1, count=2, closed_v8=1)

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

    def test_network_timings_skip_screenshot_wait_and_reject_early_update(self):
        arrivals = {ROUTE: 100, "/vue.js": 6_000_100, "/counter.js": 2_000_100,
                    FIRST: 14_000_100, SECOND: 82_500_100}
        self.assertEqual(timings(arrivals, 80_000_100), (14.0, 8.0, 2.5))
        for gesture in (13_000_100, 83_000_100):
            with self.assertRaises(RuntimeError):
                timings(arrivals, gesture)
        with self.assertRaises(RuntimeError):
            timings(dict(arrivals, **{"/vue.js": 15_000_100}), 80_000_100)

    def test_large_script_requires_the_original_code_at_the_end(self):
        script = large_source(b"f()")
        self.assertEqual(len(script), 3584 * 1024)
        self.assertTrue(script.startswith(b"/*") and script.endswith(b"*/\nf()"))
        with self.assertRaises(ValueError):
            large_source(b"")
        extended = large_source(b"f()", extended=True)
        self.assertEqual(len(extended), 8 << 20)
        self.assertTrue(extended.startswith(b"/*") and extended.endswith(b"*/\nf()"))
        with self.assertRaises(ValueError):
            large_source(bytes((8 << 20) - 5), extended=True)

    def test_ordinary_browser_check_cannot_succeed_on_the_probe_url(self):
        seen = [ARTICLE, "/vue.js", "/counter.js", FIRST, SECOND]
        log = "\n".join(("UEFI entry reached", PINNED, STARTED, COMMITTED))
        evidence(log, seen, ARTICLE)
        with self.assertRaises(RuntimeError):
            evidence(log, [ROUTE] + seen[1:], ARTICLE)
        with self.assertRaises(RuntimeError):
            evidence(log, seen)

    def test_reject_static_or_unexpected_loads(self):
        first = [ROUTE, "/counter.js", "/vue.js"]
        log = "\n".join(("UEFI entry reached", PINNED, STARTED, COMMITTED))
        evidence(log, first + [FIRST, SECOND])
        for tail in ([], [SECOND], [FIRST, FIRST], [SECOND, FIRST], [FIRST, SECOND, "/other"]):
            with self.assertRaises(RuntimeError):
                evidence(log, first + tail)


if __name__ == "__main__":
    unittest.main()
