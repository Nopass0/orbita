"""Host checks for the local Servo WebM and AC97 smoke fixture."""
from array import array
import http.client
import http.server
import math
from pathlib import Path
import runpy
import threading
import unittest


probe = runpy.run_path(str(Path(__file__).with_name("qemu-browser-servo.py")))


class FixtureTests(unittest.TestCase):
    def test_poster_to_first_frame_is_not_video_motion(self):
        blank = bytes.fromhex("172945") * 18000
        poster = blank + bytes.fromhex("b6d0f9") * 800
        scene = b"".join(i.to_bytes(3, "little") for i in range(12000))
        self.assertFalse(probe["clip_frame"](blank))
        self.assertFalse(probe["clip_frame"](poster))
        self.assertFalse(probe["clip_frame"](poster + scene))
        self.assertTrue(probe["clip_frame"](scene))

    def test_audio_is_the_clip_and_not_a_startup_beep(self):
        def tones(*freqs):
            samples = array("h")
            for f in freqs:
                for i in range(9600):
                    note = round(1000 * math.sin(math.tau * f * i / 48000))
                    samples.extend((note, note))
            return probe["clip_tones"](samples)

        self.assertEqual(tones(294, 440, 554), [294, 440, 554])
        self.assertEqual(tones(0, 0), [])
        self.assertEqual(tones(1000), [])
        self.assertEqual(tones(440), [440])
        self.assertEqual(probe["clip_tones"]([0] * 2000 + [32767] + [0] * 20000), [])

    def test_media_http_supports_valid_ranges_but_never_filesystem_paths(self):
        clip = (probe["FIXTURES"] / "orbit.webm").read_bytes()
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), probe["Site"]) as server:
            server.paths = set()
            server.received = {}
            server.media = True
            server.resize = False
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()

            def request(path, interval=None):
                conn = http.client.HTTPConnection("127.0.0.1", server.server_port, timeout=5)
                try:
                    conn.request("GET", path, headers={"Range": interval} if interval else {})
                    response = conn.getresponse()
                    return response.status, response.headers, response.read()
                finally:
                    conn.close()

            try:
                status, headers, body = request("/orbit.webm")
                self.assertEqual((status, headers["Content-Type"], body), (200, "video/webm", clip))
                status, headers, body = request("/orbit.webm", "bytes=10-20")
                self.assertEqual((status, body), (206, clip[10:21]))
                self.assertEqual(headers["Content-Range"], f"bytes 10-20/{len(clip)}")
                self.assertEqual(request("/orbit.webm", "bytes=300-")[2], clip[300:])
                self.assertEqual(request("/orbit.webm", "bytes=70-12")[0], 416)
                self.assertEqual(request("/orbit.webm", "bytes=999999-")[0], 416)
                self.assertEqual(request("/../orbit.webm")[0], 404)
                self.assertEqual(request("/clock/160-90-4-10-2400-0-0")[0], 200)
                self.assertEqual(request("/browser-media.html")[0], 200)
                self.assertEqual(request("/browser-media.html?steps")[0], 200)
                self.assertEqual(request("/playback/paused")[0], 200)
                self.assertEqual(request("/playback/advanced")[0], 200)
                self.assertEqual(request("/keys-ok")[0], 200)
                self.assertEqual(request("/keys-failed")[0], 200)
                self.assertLess(server.received["/keys-ok"], server.received["/keys-failed"])
                self.assertIn(b"event.isTrusted", request("/input.html")[2])
                self.assertIn(b"/recovered", request("/recover.html")[2])
                server.media = False
                self.assertEqual(request("/orbit.webm")[0], 404)
                self.assertEqual(request("/browser-media.html?steps")[0], 404)
            finally:
                server.shutdown()
                thread.join(timeout=5)


if __name__ == "__main__":
    unittest.main()
