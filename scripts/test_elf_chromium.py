"""Host contracts for the fixed developer Chromium test, without launching a browser."""
import hashlib
import http.client
import http.server
from pathlib import Path
import runpy
import struct
import tarfile
import tempfile
import threading
import unittest
from unittest.mock import patch
import zlib

HERE = Path(__file__).parent
fixture = runpy.run_path(str(HERE / "elf-fixture.py"))
runner = runpy.run_path(str(HERE / "qemu-elf.py"))
chrome = runner["chromium"]


class ChromiumDiagnostic(unittest.TestCase):
    def test_archive_supplies_one_verb_and_no_program_or_user_url(self):
        ids = {row[0] for row in fixture["catalog"](["chromium"])}
        self.assertTrue({"chromium", "deb-fonts-dejavu-core"} <= ids)
        with tempfile.TemporaryDirectory() as tmp:
            for suite in ("chromium-dom", "chromium-frame", "chromium-http",
                          "chrome-dom", "chrome-frame", "chrome-http"):
                profile = suite.split("-")[0]
                self.assertEqual(fixture["script"](suite), ([profile], [["@" + suite]]))
                self.assertIn(suite, runner["REQUIRED"])
                output = Path(tmp) / f"{suite}.tgz"
                with patch.dict(fixture["archive"].__globals__, catalog=lambda _: []):
                    fixture["archive"](suite, output, Path(tmp), False)
                with tarfile.open(output) as tar:
                    self.assertEqual(tar.getnames(), ["test.args"])
                    self.assertEqual(tar.extractfile("test.args").read(), f"@{suite}\n".encode())

    def test_static_document_and_external_resources_have_the_same_style_and_script(self):
        files = chrome["resources"]()
        self.assertEqual(set(files), {"/test.html", "/sky.css", "/sky.js"})
        html = files["/test.html"][1]
        self.assertIn(b'<script src="/sky.js">', html)
        self.assertIn(b'href="/sky.css"', html)
        self.assertNotIn(b"<output>42</output>", html)
        self.assertIn(b"ctx.fillRect", files["/sky.js"][1])
        self.assertIn(b".live #signal", files["/sky.css"][1])
        for mime, data in files.values():
            self.assertNotIn(b"http:", data)
            self.assertNotIn(b"https:", data)
        with patch.dict(chrome["resources"].__globals__, DIGEST="0" * 64):
            with self.assertRaisesRegex(ValueError, "differs"):
                chrome["resources"]()

    def test_loopback_rejects_other_hosts_paths_and_queries(self):
        files = chrome["resources"]()
        served = set()
        handler = chrome["handler"](files, served)
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
            server.daemon_threads = False
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                def get(path, host=chrome["HOST"]):
                    client = http.client.HTTPConnection(*server.server_address, timeout=3)
                    try:
                        client.request("GET", path, headers={"Host": host})
                        response = client.getresponse()
                        return response.status, response.getheader("Content-Type"), response.read()
                    finally:
                        client.close()

                self.assertEqual(get("/test.html", "other.invalid")[0], 404)
                for path in ("/", "/../sky.css", "/sky.js?x=1", "/tmp/test"):
                    self.assertEqual(get(path)[0], 404)
                self.assertFalse(served)
                for path, (mime, data) in files.items():
                    self.assertEqual(get(path), (200, mime + "; charset=utf-8", data))
            finally:
                server.shutdown()
                thread.join()
        self.assertEqual(served, set(files))

    def test_verify_requires_guest_output_not_an_empty_page_or_a_servo_frame(self):
        # A deliberately blank PNG demonstrates that a valid serial transfer,
        # correct dimensions, CRCs and a matching digest do not prove a paint.
        def chunk(tag, data):
            return (len(data).to_bytes(4, "big") + tag + data
                    + zlib.crc32(tag + data).to_bytes(4, "big"))

        header = struct.pack(">IIBBBBB", 800, 450, 8, 2, 0, 0, 0)
        png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
               + chunk(b"IDAT", zlib.compress(b"\0" * (2401 * 450))) + chunk(b"IEND", b""))
        rows = [f"[app] elf: chromium PNG {len(png)} {hashlib.sha256(png).hexdigest()}"]
        rows.extend(f"[app] elf: chromium row {i // 96} {png[i:i+96].hex()}"
                    for i in range(0, len(png), 96))
        log = "\n".join(rows)
        with self.assertRaisesRegex(ValueError, "title pixels"):
            chrome["verify"](log, runner["graphics"])
        with self.assertRaisesRegex(ValueError, "title pixels"):
            chrome["verify"](log.replace("chromium", "chrome"), runner["graphics"], "chrome")
        with self.assertRaisesRegex(ValueError, "single guest frame"):
            chrome["verify"](log, runner["graphics"], "chrome")
        with self.assertRaisesRegex(ValueError, "unexpected browser profile"):
            chrome["verify"](log, runner["graphics"], "servo")
        for invalid in ("", log.replace("chromium", "servo"), log + "\n" + log, log[:-2]):
            with self.assertRaises(ValueError):
                chrome["verify"](invalid, runner["graphics"])

    def test_chrome_sandbox_failure_cannot_pass_with_stale_dom_markers(self):
        failure = ("UEFI entry reached\nring3: fault-kill ok=true\n"
                   "elf: x86_64 syscall FS SSE OK ticks=1\nautorun3 elf-probe exit=0 ring3\n"
                   "[app] FATAL:sandbox/linux/suid/client/setuid_sandbox_host.cc:172\n")
        for suite in ("chrome-dom", "chrome-frame", "chrome-http"):
            log = failure + "\n".join(runner["REQUIRED"][suite])
            with self.assertRaisesRegex(ValueError, "Linux sandbox"):
                runner["verify"](suite, log)

    def test_guest_costs_must_match_the_profile_dependency_set(self):
        catalog = fixture["catalog"]
        pins = list(catalog(["chrome"]))
        length = sum(p[1] for p in pins)
        packages = (f"[app] elf: packages count={len(pins)} bytes={length} verify_us=300 "
                    "unpack_us=80 prepare_us=0 slowest=chrome slowest_us=73\r\n")
        engine = "[app] elf: browser engine=chrome run_us=1578\r\n"
        good = packages + "other log line\n" + engine
        self.assertIsNone(chrome["timings"]("", "chrome", catalog))
        version = chrome["timings"](packages, "chrome", catalog, packages_only=True)
        self.assertEqual(version["slowest_us"], 73)
        self.assertNotIn("run_us", version)
        for bad in (good, packages + packages, packages.replace(str(length), "1")):
            with self.assertRaises(ValueError):
                chrome["timings"](bad, "chrome", catalog, packages_only=True)
        costs = chrome["timings"](good, "chrome", catalog)
        self.assertEqual((costs["slowest"], costs["slowest_us"], costs["run_us"]), ("chrome", 73, 1578))
        for bad in (engine, packages, packages + good, good + engine,
                    good.replace(str(length), "1"), good.replace("slowest_us=73", "slowest_us=81"),
                    good.replace("slowest=chrome", "slowest=servo"),
                    good.replace("engine=chrome", "engine=chromium"),
                    good.replace("verify_us=300", "verify_us=-1")):
            with self.assertRaises(ValueError):
                chrome["timings"](bad, "chrome", catalog)

    def test_dynamic_values_must_come_from_the_dom(self):
        log = ("UEFI entry reached\nring3: fault-kill ok=true\n"
               "[app] elf: x86_64 syscall FS SSE OK ticks=1\n"
               "[app] elf: @chromium-dom exit=0\nautorun3 elf-probe exit=0 ring3\n")
        source = chrome["SOURCE"].read_text(encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "missing guest evidence"):
            runner["verify"]("chromium-dom", log + source)
        valid = log + '<body class="live"><output>42</output><em class="moon">'
        runner["verify"]("chromium-dom", valid)
        with self.assertRaisesRegex(ValueError, "missing guest evidence"):
            runner["verify"]("chrome-dom", valid)
        runner["verify"]("chrome-dom", valid.replace("chromium", "chrome"))
