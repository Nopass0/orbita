"""Network-free tests for the public HTML and CSS collector."""
import runpy
import unittest
from pathlib import Path
from unittest import mock

compat = runpy.run_path(str(Path(__file__).with_name("web-compat.py")))
BASE = "https://www.youtube.com/"


class Collector(unittest.TestCase):
    def test_resource_selection_is_bounded_and_text_only(self):
        links = compat["Links"]()
        links.feed("""
            <link rel="prefetch" href="profile.css">
            <link rel="stylesheet" crossorigin=use-credentials href="signed.css">
            <link rel="stylesheet" type="video/mp4" href="clip.css">
            <link disabled rel="stylesheet" href="unused.css">
            <link rel="STYLESHEET" crossorigin="anonymous" href="one.css">
            <link rel="stylesheet" href="two.css">
            <link rel="stylesheet" href="three.css">
            <link rel="stylesheet" href="four.css">
            <link rel="stylesheet" href="too-many.css">
            <img src="picture.png"><script src="remote.js"></script><video src="film.mp4">
        """)
        self.assertEqual(links.hrefs, ["one.css", "two.css", "three.css", "four.css"])

    def test_service_allowlist_and_no_locations_outside_the_profile(self):
        def style(ref):
            return compat["style_url"](BASE, ref, compat["TARGETS"]["youtube"])

        self.assertEqual(style("theme.css"), BASE + "theme.css")
        self.assertEqual(style("//www.ytimg.com/sheet.css"), "https://www.ytimg.com/sheet.css")
        for ref in ("http://www.youtube.com/public.css", "https://www.twitch.tv/part.css",
                    "//www.youtube.com:9000/d.css", "//user@www.youtube.com/open.css",
                    "//www.youtube.com.other.com/style.css", "data:,x.css", "plain.css?x",
                    "index.m3u8", "video.webm", "path%3f.css", "x.css\n", "x" * 2200 + ".css"):
            self.assertIsNone(style(ref), ref)

    def test_reject_redirect_and_cors_and_non_stylesheets_before_body(self):
        self.assertIsNone(compat["NoRedirect"]().redirect_request())
        for mime, origins in (("text/css", None), ("text/css", ["*","*"]),
                              ("video/mp4", ["*"]), ("audio/ogg", ["*"])):
            with mock.patch.object(compat["request"], "build_opener") as opener:
                response = opener.return_value.open.return_value.__enter__.return_value
                response.status = 200
                response.headers.get_content_type.return_value = mime
                response.headers.get_all.return_value = origins
                response.headers.get.return_value = "identity"
                with self.assertRaises(ValueError):
                    compat["get"]("https://www.ytimg.com/st.css", True, "text/css", BASE[:-1])
                response.read.assert_not_called()


if __name__ == "__main__":
    unittest.main()
