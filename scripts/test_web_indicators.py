"""Negative checks for the V8 gesture and frame assertions."""
from http.client import HTTPConnection
from http.server import HTTPServer
from pathlib import Path
import runpy
from threading import Thread
import unittest

import web_indicators as probe

WEB = runpy.run_path(str(Path(__file__).with_name("qemu-web.py")))


def sample(progress, meter, *, updated, light=False, swap=False, break_run=False):
    width, height = 360, 320
    data = bytearray(b"\xff\xff\xff" * (width * height))
    axis = height - 40
    rows = [100, 210]
    if swap:
        rows.reverse()
    colors = [probe.ACCENT, probe.SUCCESS if updated else probe.DANGER]
    for y, size, palette in zip(rows, (progress, meter), colors):
        for row in range(y, y + 8):
            offset = 3 * (width * row + (width - probe.WIDTH) // 2)
            data[offset:offset + 3 * size] = bytes(palette[int(light)]) * size
            if break_run:
                data[offset + 84:offset + 87] = b"\xff\xff\xff"
    return (width, height, data), (width // 2, axis)


class Indicators(unittest.TestCase):
    def test_both_bars_change_size_and_meter_changes_region(self):
        for updated, size in ((False, 64), (True, 192)):
            for light in (False, True):
                screen, button = sample(size, size, updated=updated, light=light)
                values = probe.measure(screen, button, updated)
                self.assertEqual((values["progress_px"], values["meter_px"]), (size, size))
                self.assertEqual(values["meter"], "good" if updated else "critical")

    def test_stale_wrong_color_broken_order_and_partial_frames_fail(self):
        for widths, options in [
            ((64, 64), {}), ((192, 64), {}), ((64, 192), {}),
            ((192, 192), {"updated": False}), ((192, 192), {"swap": True}),
            ((192, 192), {"break_run": True}), ((256, 256), {}),
        ]:
            screen, button = sample(*widths, **{"updated": True, **options})
            with self.subTest(options=options, widths=widths), self.assertRaises(AssertionError):
                probe.measure(screen, button, True)
        with self.assertRaises(ValueError):
            probe.measure((360, 320, b""), (180, 280), False)

    def test_server_only_releases_next_values_for_an_exact_post(self):
        class QuietSite(WEB["Site"]):
            def log_message(self, *args):
                pass

        with HTTPServer(("127.0.0.1", 0), QuietSite) as http:
            WEB["prepare"](http, False)
            probe.prepare(http, WEB["TEST_SITE"])
            self.assertEqual(len(probe.BODY), 12288)
            self.assertNotIn("/oversize", http.sources)
            self.assertNotIn(b'"power":75', http.sources["/indicators"][1])
            origin = f"http://10.0.2.2:{http.server_port}"
            mime = "text/plain;charset=UTF-8"
            for method, source, kind, data, status in [
                ("GET", origin, mime, b"", 405),
                ("POST", origin, mime, probe.BODY[:-1], 400),
                ("POST", origin, mime, probe.BODY + b"x", 400),
                ("POST", origin, mime, b"x" * 12288, 400),
                ("POST", "null", mime, probe.BODY, 400),
                ("POST", origin, "application/json", probe.BODY, 400),
                ("POST", origin, mime, probe.BODY, 200),
            ]:
                worker = Thread(target=http.handle_request, daemon=True)
                worker.start()
                conn = HTTPConnection(*http.server_address, timeout=4)
                try:
                    conn.request(method, "/sample", data, {"Origin": source, "Content-Type": kind})
                    reply = conn.getresponse()
                    self.assertEqual(reply.status, status)
                    self.assertEqual(b'"power":75' in reply.read(), status == 200)
                finally:
                    conn.close()
                    worker.join(timeout=4)
                self.assertFalse(worker.is_alive())
            self.assertEqual(http.seen, ["/sample"])


if __name__ == "__main__":
    unittest.main()
