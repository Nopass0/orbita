"""The watch-page recording has exactly one optional, visually guarded input."""
from pathlib import Path
import runpy
from unittest import TestCase
from unittest.mock import Mock, patch

import web_watch_button as button


def video():
    return dict(v8=dict(direct=True, memory_ok=True, document=2),
                page_sample=dict(document=2, state="busy"),
                script_sample=dict(document=2, status="published"),
                media=dict(video_elements=1, selected_sources=0, mse_attached=0),
                decoder=dict.fromkeys(("target", "keys", "playing", "play_called", "failed", "live_pending"), 0),
                playback=dict(play_requested=0))


def frame():
    # A synthetic positive and a changed control. No site content in the tests.
    pixels = bytearray(1920 * 1080 * 3)
    def area(x, y, w, h, rgb):
        for row in range(y, y+h):
            begin = (row*1920+x)*3
            pixels[begin:begin+w*3] = bytes(rgb)*w
    area(483, 317, 890, 76, [255]*3)
    area(483, 393, 22, 440, [255]*3)
    x, y = button.CENTER
    area(x-34, y-23, 68, 46, [255, 0, 57])
    for shift in range(-9, 10):
        area(x-6, y+shift, 18-2*abs(shift), 1, [255]*3)
    return (1920, 1080, pixels), area


class WatchButton(TestCase):
    def test_needs_player_and_triangle(self):
        image, paint = frame()
        self.assertTrue(button.visible(image))
        self.assertFalse(button.visible((1080, 1920, image[2])))
        self.assertFalse(button.visible((1920, 1080, bytes(3))))
        paint(934, 628, 20, 20, [255, 0, 57])
        self.assertFalse(button.visible(image))
        image, paint = frame()
        paint(785, 410, 60, 390, [245]*3)
        self.assertFalse(button.visible(image))

    def test_requires_current_single_unstarted_target(self):
        self.assertTrue(button.waiting(video(), 2))
        for group, row in video().items():
            for name, current in row.items():
                data = video()
                data[group][name] = not current if isinstance(current, bool) else (current + 1 if isinstance(current, int) else "failed")
                self.assertFalse(button.waiting(data, 2), (group, name))

    def press(self, images, statuses, **fields):
        import gui_fixture
        report = dict(origin="www.youtube.com", page="watch", status=200, opened_after_navigation=False,
                      sample=video())
        report.update(fields)
        qmp, touch = Mock(), Mock()
        now = 0.
        observed = iter(statuses)

        def advance(seconds):
            nonlocal now
            now += seconds

        with patch("web_origins.scripts_published", return_value=True), \
                patch("web_watch_button.time.sleep", advance), patch("web_watch_button.time.monotonic", lambda: now), \
                patch.dict(gui_fixture.gui, read_ppm=Mock(side_effect=images)), patch("gui_fixture.touch", touch):
            result = button.attempt(qmp, Path("/tmp"), report, lambda: next(observed, {}), 0, 20)
        self.result = result
        return result["status"], touch

    def test_two_frames_and_final_state_check_precede_only_press(self):
        image, _ = frame()
        status, touch = self.press([image, image], [video()]*3)
        self.assertEqual(status, "pressed")
        self.assertEqual(touch.call_count, 1)
        self.assertEqual(touch.call_args.args[1:], button.CENTER)
        status, touch = self.press([image, image], [video(), video(), {}])
        self.assertEqual(status, "state_changed")
        touch.assert_not_called()
        status, touch = self.press([image, (0, 0, b""), image]*2, [video()]*3+[{}]*3)
        self.assertEqual(status, "not_matched")
        touch.assert_not_called()

    def test_visible_before_all_resources_arrive_still_requires_two_fresh_frames(self):
        image, _ = frame()
        loading = video()
        loading["page_sample"]["state"] = "network"
        status, touch = self.press([image, image], [loading]*3)
        self.assertEqual(status, "pressed")
        self.assertEqual(touch.call_count, 1)
        self.assertEqual(self.result, dict(status="pressed", sent_ms=500, checked=2, matched=2))
        status, touch = self.press([image, image], [loading, {}, loading])
        self.assertEqual(status, "not_matched")
        self.assertEqual(self.result["matched"], 2)
        touch.assert_not_called()
        started = video()
        started["decoder"]["playing"] = 1
        status, touch = self.press([image, image], [loading, loading, started])
        self.assertEqual(status, "state_changed")
        touch.assert_not_called()

    def test_unpublished_or_failed_watch_document_never_triggers_a_click(self):
        draft = video()
        draft["page_sample"]["state"] = "document"
        late = video()
        late["script_sample"]["status"] = "failed"
        status, touch = self.press([], [draft, late]*100)
        self.assertEqual(status, "not_matched")
        self.assertEqual(self.result["checked"], 0)
        touch.assert_not_called()

    def test_other_navigation_excluded_before_pixel_read(self):
        for change in ({"origin": "www.twitch.tv"}, {"status": 429}, {"opened_after_navigation": True},
                       {"page": "home"}):
            status, touch = self.press([], [], **change)
            self.assertEqual(status, "ineligible")
            touch.assert_not_called()

    def test_only_an_explicit_recorded_direct_desktop_watch_probe(self):
        path = str(Path(__file__).with_name("qemu-web-online.py"))
        base = [path, "--out", "unused", "--scripts", "--settle-seconds", "75", "--watch-pages",
                "--watch-button", "--record-navigation", "--check-playback", "frames",
                "--observe-after", "30", "--origin-site", "youtube"]
        with patch("gui_fixture.run") as run, patch("sys.stderr"):
            online = runpy.run_path(path)["main"]
            with patch("sys.argv", base):
                online()
            run.assert_called_once()
            run.reset_mock()
            for options in (base[:-2], base+["--proxy"], base+["--phone"],
                            base+["--origin-site", "twitch"], base+["--observe-after", "19"],
                            base+["--check-playback", "request"],
                            [s for s in base if s != "--record-navigation"]):
                with patch("sys.argv", options), self.assertRaises(SystemExit):
                    online()
            run.assert_not_called()
