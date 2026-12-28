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
                           progressive=False, live=True, single_file=False, program_date_time=dated,
                           first_sent=threading.Event(), sent_playlists=[] if dated else None)


def request(server, path, sink=None, headers=None):
    handler = SimpleNamespace(server=server, path=path, send_response=Mock(), headers=headers or {},
                              send_header=Mock(), end_headers=Mock(), wfile=sink or BytesIO())
    HLS["Site"].do_GET(handler)
    handler.send_response.assert_called_once_with(200)
    payload = handler.wfile.getvalue()
    handler.send_header.assert_any_call("Content-Length", str(len(payload)))
    return payload


class SingleFile(unittest.TestCase):
    @staticmethod
    def site(ts):
        return SimpleNamespace(responses=HLS["single_file_site"](ts), seen=[], receipts=[],
                               live=False, adaptive=False, progressive=False, single_file=True)

    def test_exact_offsets_cover_the_unmodified_audio_and_video_bytes(self):
        for ts in (False, True):
            server = self.site(ts)
            index = "/v/whole.m3u8"
            name = "whole.ts" if ts else "whole.m4s"
            body = "/v/" + name
            self.assertEqual(list(server.responses), ["/", index, body])
            self.assertIn(b'src="v/whole.m3u8"', request(server, "/"))
            text = request(server, index).decode("ascii")
            lines = text.splitlines()
            self.assertEqual(lines[-1], "#EXT-X-ENDLIST")
            self.assertEqual(lines.count(name), 2)
            data = request(server, body)
            HLS["check_single_file_delivery"](server)
            offset = 0
            folder = HLS["FIXTURES"]
            if ts:
                self.assertNotIn("#EXT-X-MAP", text)
            else:
                init = (folder / "init.mp4").read_bytes()
                offset = len(init)
                self.assertIn(f'#EXT-X-MAP:URI="{name}",BYTERANGE="{offset}@0"', lines)
                self.assertEqual(data[:offset], init)
            ranges = [i for i, line in enumerate(lines) if line.startswith("#EXT-X-BYTERANGE:")]
            self.assertEqual(len(ranges), 2)
            for n, i in enumerate(ranges):
                part = (folder / (f"ts{n}.ts" if ts else f"part{n}.m4s")).read_bytes()
                self.assertEqual(lines[i - 1:i + 2], [
                    "#EXTINF:1.000000,", f"#EXT-X-BYTERANGE:{len(part)}@{offset}", name])
                self.assertEqual(data[offset:offset + len(part)], part)
                offset += len(part)
            self.assertEqual(len(data), offset)

    def test_header_retry_missing_body_and_short_write_are_rejected(self):
        for error in ("range", "retry", "missing", "short"):
            server = self.site(False)
            page, index, body = server.responses
            request(server, page)
            request(server, index)
            if error == "range":
                request(server, body, headers={"Range": "bytes=0-1023"})
            elif error == "retry":
                request(server, body)
                request(server, body)
            elif error == "short":
                writer = Mock()
                writer.write.return_value = 1
                writer.getvalue.return_value = server.responses[body][1]
                request(server, body, sink=writer)
            with self.assertRaises(RuntimeError):
                HLS["check_single_file_delivery"](server)

    def test_flags_require_complete_vod(self):
        main = HLS["main"]
        for options in ([], ["--ts"], ["--progressive"], ["--ts", "--progressive"],
                        ["--master"], ["--live"], ["--dash"], ["--adaptive"],
                        ["--mp4", "av1"], ["--webm", "vp9"], ["--captions"],
                        ["--in-band-video"], ["--program-date-time"]):
            args = ["qemu-hls.py", "--out", ".", "--single-file", *options]
            sentinel = Mock(side_effect=AssertionError)
            valid = options in ([], ["--ts"])
            with (patch.object(sys, "argv", args), redirect_stderr(StringIO()),
                  patch.dict(main.__globals__, ThreadingHTTPServer=sentinel),
                  self.assertRaises(AssertionError if valid else SystemExit) as error):
                main()
            if valid:
                sentinel.assert_called_once()
            else:
                sentinel.assert_not_called()
                self.assertEqual(error.exception.code, 2)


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
