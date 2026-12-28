"""Inspect the local HLS fixture responses without starting QEMU or a socket."""
from contextlib import redirect_stderr
from datetime import datetime
from io import BytesIO, StringIO
from pathlib import Path
import runpy
import sys
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

HLS = runpy.run_path(str(Path(__file__).with_name("qemu-hls.py")))
PLAYLIST = "/v/live.m3u8"
INIT = "/v/init.mp4"
A, B = "/v/part0.m4s", "/v/part1.m4s"


def fixture(dated):
    return SimpleNamespace(responses=HLS["live_site"](dated), seen=[], adaptive=False,
                           progressive=False, live=True, program_date_time=dated,
                           first_sent=threading.Event(), sent_playlists=[] if dated else None)


def request(server, path, sink=None):
    handler = SimpleNamespace(server=server, path=path, send_response=Mock(),
                              send_header=Mock(), end_headers=Mock(), wfile=sink or BytesIO())
    HLS["Site"].do_GET(handler)
    handler.send_response.assert_called_once_with(200)
    payload = handler.wfile.getvalue()
    handler.send_header.assert_any_call("Content-Length", str(len(payload)))
    return payload


class DatedLive(unittest.TestCase):
    def test_overlap_preserves_capture_instant_across_date_and_zone(self):
        for extra in (False, True):
            server = fixture(True)
            request(server, "/")
            first = request(server, PLAYLIST)
            if extra:
                self.assertEqual(request(server, PLAYLIST), first)
            self.assertNotIn(b"#EXT-X-ENDLIST", first)
            self.assertNotIn(b"part1.m4s", first)
            for path in (INIT, A):
                self.assertEqual(request(server, path), HLS["RESPONSES"][path][1])
            last = request(server, PLAYLIST)
            self.assertIn(b"#EXT-X-ENDLIST", last)
            self.assertEqual(request(server, B), HLS["RESPONSES"][B][1])
            HLS["check_live_delivery"](server.seen, server.sent_playlists)
            dates = []
            for data in (first, last):
                self.assertIn(b"#EXT-X-MEDIA-SEQUENCE:7\n", data)
                self.assertEqual(data.count(b"\npart0.m4s\n"), 1)
                dates.extend(datetime.fromisoformat(line.split(":", 1)[1])
                             for line in data.decode("ascii").splitlines()
                             if line.startswith("#EXT-X-PROGRAM-DATE-TIME:"))
            self.assertEqual(len(dates), 3)
            self.assertEqual(dates[0], dates[1])
            self.assertEqual((dates[2] - dates[1]).total_seconds(), 1)

    def test_incomplete_body_does_not_publish_final_group(self):
        server = fixture(True)
        sink = Mock()
        sink.write.side_effect = BrokenPipeError
        with self.assertRaises(BrokenPipeError):
            request(server, A, sink)
        self.assertFalse(server.first_sent.is_set())
        self.assertNotIn(b"part1.m4s", request(server, PLAYLIST))

    def test_duplicate_segment_missing_or_corrupted_update_fails(self):
        normal = ["/", PLAYLIST, INIT, A, PLAYLIST, B]
        first, last = HLS["DATED_FIRST"], HLS["DATED_LAST"]
        for seen, lists in (
                (normal, [first]), (normal, [first, first]), (normal, [last, first]),
                (normal, [first, last.replace(b".125Z", b".124Z")]),
                (normal + [A], [first, last]), (normal[:-1], [first, last]),
                (normal[:2] + [PLAYLIST, PLAYLIST] + normal[2:], [first] * 3 + [last])):
            with self.assertRaises(RuntimeError):
                HLS["check_live_delivery"](seen, lists)

    def test_undated_scenario_keeps_original_payloads(self):
        server = fixture(False)
        bodies = [request(server, path) for path in ("/", PLAYLIST, INIT, A, PLAYLIST, B)]
        HLS["check_live_delivery"](server.seen, server.sent_playlists)
        for name, data in zip(("live-first", "live-final"), (bodies[1], bodies[4])):
            self.assertEqual(data, (HLS["FIXTURES"] / f"{name}.m3u8").read_bytes())

    def test_flag_requires_live_only(self):
        main = HLS["main"]
        for options in ([], ["--ts"], ["--live", "--progressive"]):
            args = ["qemu-hls.py", "--out", ".", "--program-date-time", *options]
            with (patch.object(sys, "argv", args), redirect_stderr(StringIO()),
                  patch.dict(main.__globals__, ThreadingHTTPServer=Mock(side_effect=AssertionError)),
                  self.assertRaises(SystemExit) as error):
                main()
            self.assertEqual(error.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
