"""Network-free tests for the public HTML and CSS collector."""
import io
import runpy
import tempfile
import unittest
from pathlib import Path
from unittest import mock
from urllib.parse import urljoin

compat = runpy.run_path(str(Path(__file__).with_name("web-compat.py")))
BASE = "https://www.youtube.com/"


class Collector(unittest.TestCase):
    def test_host_timing_excludes_validation_and_does_not_repeat_requests(self):
        with mock.patch.object(compat["request"], "build_opener") as opener, \
                mock.patch.object(compat["time"], "perf_counter_ns", side_effect=[5, 22, 35, 41]):
            response = opener.return_value.open.return_value.__enter__.return_value
            response.status = 200
            response.headers.get_content_type.return_value = "text/html"
            response.headers.get.return_value = "identity"
            response.read.return_value = b"<main>"
            events = []
            self.assertEqual(compat["get"](BASE, False, "text/html", timings=events), b"<main>")
            self.assertEqual(events, [("text/html", 6, 17, 6)])
            opener.return_value.open.assert_called_once()
            response.read.assert_called_once_with(compat["CAP"] + 1)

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

    def test_developer_pages_are_selected_explicitly_and_quarantined_by_profile(self):
        self.assertEqual(compat["PAIRS"]["both"], ("youtube", "twitch"))
        for name, expected in (("github", "https://github.com/rust-lang/rust"),
                               ("pypi", "https://pypi.org/project/requests/"),
                               ("sponsors", "https://pypi.org/sponsors/"),
                               ("crates", "https://crates.io/")):
            calls = []

            def receive(url, mobile, mime, origin=None, *, language):
                self.assertEqual(language, "ru")
                calls.append((url, mobile, mime, origin))
                return (b'<link rel="stylesheet" href="/one.css">'
                        b'<link rel="stylesheet" href="https://www.youtube.com/other.css">'
                        b'<script src="/skip.js"></script>')

            with mock.patch.dict(compat["page"].__globals__, {"get": receive}):
                self.assertEqual(len(list(compat["page"](name, True))), 2)
            self.assertEqual(calls[0], (expected, True, "text/html", None))
            self.assertEqual(calls[1], (urljoin(expected, "/one.css"), True, "text/css", None))

    def test_offline_grid_collects_only_local_sources(self):
        with mock.patch.object(compat["request"], "build_opener") as network:
            html, css = compat["page"]("grid", False)
            network.assert_not_called()
        self.assertEqual(html[0], "https://grid.example/")
        self.assertEqual(css[0], "https://grid.example/grid.css")
        self.assertIn(b'href="/grid.css"', html[1])
        self.assertIn(b"grid-template-areas", css[1])

    def test_unavailable_stylesheets_cannot_pass_as_a_styled_page(self):
        def blocked(url, mobile, mime, origin=None, *, language):
            if mime == "text/html":
                return b'<link rel="stylesheet" href="/main.css"><h1>News</h1>'
            raise OSError("unavailable")

        with mock.patch.dict(compat["page"].__globals__, {"get": blocked}):
            with self.assertRaisesRegex(ValueError, "all selected stylesheets"):
                list(compat["page"]("pypi", False))

    def test_repeated_measurements_must_be_reported_by_every_view(self):
        with mock.patch.object(compat["subprocess"], "run") as run:
            run.return_value.returncode = 0
            run.return_value.stdout = "test result: ok. 1 passed;"
            replay = compat["replay"]
            with mock.patch("sys.stderr", io.StringIO()) as stderr, mock.patch("sys.stdout", io.StringIO()):
                self.assertFalse(replay("grid", False, Path("tests"), samples=7))
                self.assertIn("Rebuild", stderr.getvalue())
                self.assertEqual(run.call_args.kwargs["env"]["ORBITA_STATIC_SAMPLES"], "7")
                run.return_value.stdout += "forced CSS/layout, 7 samples," * len(compat["VIEWS"])
                self.assertFalse(replay("grid", False, Path("tests"), samples=7))
                for phase in ("decode document bytes", "parse HTML into DOM", "compile complete CSS"):
                    run.return_value.stdout += f"{phase}, 7 samples,"
                for phase in ("apply CSS and build boxes", "measure text and reflow"):
                    run.return_value.stdout += f"{phase}, 7 samples," * len(compat["VIEWS"])
                self.assertTrue(replay("grid", False, Path("tests"), samples=7))

    def test_language_is_shared_by_page_and_its_styles(self):
        calls = []

        def response(url, mobile, mime, origin=None, *, language):
            calls.append((mime, language))
            return b'<link rel="stylesheet" href="/main.css">'

        with mock.patch.dict(compat["page"].__globals__, {"get": response}):
            list(compat["page"]("pypi", False, "en"))
        self.assertEqual(calls, [("text/html", "en"), ("text/css", "en")])

    def test_replay_requires_original_relative_assets_and_four_stylesheets(self):
        def collect(html, css):
            def response(url, mobile, mime, origin=None, *, language):
                return html if mime == "text/html" else css

            with mock.patch.dict(compat["page"].__globals__, {"get": response}):
                return compat["pypi_sources"](True)

        body = b"".join(f'<link rel="stylesheet" href="/static/css/{n}.css">'.encode()
                        for n in range(4))
        original = body + b'<script src="unused.js"></script>'
        assets = collect(original, b"main{color:blue}")
        self.assertEqual(len(assets), 5)
        self.assertEqual(assets["/project/requests/"][1], original)
        self.assertEqual(assets["/static/css/2.css"][1], b"main{color:blue}")
        for document, sheet in ((b"<base href='/outside/'>" + body, b""),
                                (body.replace(b"0.css", b"1.css"), b""),
                                (body.replace(b"/static/", b"https://pypi.org/static/"), b""),
                                (body, b'@import "more.css"')):
            with self.assertRaises(RuntimeError):
                collect(document, sheet)

    def test_paint_exports_only_completed_rasters_and_separates_user_agents(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp)
            output = source / "frames"
            (source / "0").write_text("HTML must remain temporary")
            with mock.patch.dict(compat["save_views"].__globals__, {"VIEWS": [(2, 1), (3, 1)]}):
                (source / "page-2x1.ppm").write_bytes(b"P6\n2 1\n255\nabcdef")
                (source / "page-3x1.ppm").write_bytes(b"P6\n3 1\n255\nshort")
                with self.assertRaises(ValueError):
                    compat["save_views"](source, output, "fixture", True)
                self.assertFalse(list(output.iterdir()))
                (source / "page-3x1.ppm").write_bytes(b"P6\n3 1\n255\nabcdefghi")
                for phone in (True, False):
                    compat["save_views"](source, output, "fixture", phone)
                self.assertEqual(sorted(p.name for p in output.iterdir()), [
                    "fixture-desktop-2x1.ppm", "fixture-desktop-3x1.ppm",
                    "fixture-mobile-2x1.ppm", "fixture-mobile-3x1.ppm",
                ])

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
