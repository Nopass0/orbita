"""Optional single button press on the fixed, silent YouTube recording test.

This helper never accepts a URL, coordinates or a selector from a caller.
It is separate from the ordinary keyboard-only observation.
"""
from pathlib import Path
import time

CENTER = (940, 638)


def visible(frame):
    """Match one 68 by 48 Play glyph inside the stock 1920 by 1080 watch layout."""
    w, h, data = frame
    if (w, h) != (1920, 1080) or len(data) != w * h * 3:
        return False

    def pixel(x, y):
        i = 3 * (w * y + x)
        return data[i:i+3]

    def red(rgb):
        r, g, b = rgb
        return r > 190 and g < 60 and b < 115

    cx, cy = CENTER
    # The black video rectangle and white page margin exclude the header,
    # browsers at a different zoom, posters, most overlays and other tabs.
    if not all(max(pixel(x, y)) < 27 for x in (544, 629, 801, 1065, 1290, 1346)
               for y in (424, 513, 618, 707, 798)):
        return False
    if not all(min(pixel(x, y)) > 224 for x, y in
               ((495, 426), (495, 616), (495, 790), (653, 374), (900, 374), (1080, 374))):
        return False
    # Demand both sides of each edge and the right-facing white triangle.
    if not all(max(pixel(cx + x, cy + y)) < 27 for x, y in
               ((0, -30), (0, 30), (-42, 0), (42, 0), (-36, -24), (36, 24))):
        return False
    if not all(red(pixel(cx + x, cy + y)) for x in (-24, -16, -8, 0, 8, 16, 24)
               for y in (-16, 16)):
        return False
    if not all(red(pixel(cx + x, cy + y)) for x in (-28, -18, -12, 15, 24, 28)
               for y in (-8, 0, 8)):
        return False
    if not all(red(pixel(cx + x, cy + y)) for x, y in ((6, -8), (6, 8), (0, -10), (0, 10))):
        return False
    return all(min(pixel(cx + x, cy + y)) > 196 for x, y in
               ((-4, -4), (-4, 4), (-4, 0), (0, 0), (4, 0)))


def waiting(sample, document):
    """Require the same native document and a single unstarted video."""
    page = sample.get("page_sample", {})
    script = sample.get("script_sample", {})
    worker = sample.get("v8", {})
    media = sample.get("media", {})
    decoder = sample.get("decoder", {})
    playback = sample.get("playback", {})
    return (worker.get("direct") is True and worker.get("memory_ok") is True
            and worker.get("document") == document == page.get("document") == script.get("document")
            and page.get("state") in ("network", "busy", "ready", "idle")
            and script.get("status") == "published"
            and media.get("video_elements") == 1 and media.get("selected_sources") == 0
            and media.get("mse_attached") == 0 and playback.get("play_requested") == 0
            and all(decoder.get(k) == 0 for k in
                    ("target", "keys", "playing", "play_called", "failed", "live_pending")))


def attempt(qmp, scratch: Path, report, sample, started, seconds):
    """Two consecutive matching frames and a fresh status must agree before the press."""
    from gui_fixture import gui, touch
    from web_origins import HOSTS, scripts_published
    if (report.get("origin") != HOSTS[0] or report.get("page") != "watch"
            or report.get("status") != 200 or report.get("opened_after_navigation") is not False
            or not scripts_published(report)):
        return {"status": "ineligible"}
    document = report["sample"]["script_sample"]["document"]
    target = scratch / "watch-button.ppm"
    # A poster can replace the button while a published document still
    # fetches assets. Count observations, never the contents of the page.
    streak = checked = matches = 0
    deadline = started + min(23, seconds - 5)
    while time.monotonic() < deadline:
        # Pace from completion so that a slow guest never causes a burst.
        time.sleep(.25 if time.monotonic() - started < 6 else 1)
        if time.monotonic() >= deadline:
            break
        if not waiting(sample(), document):
            streak = 0
            continue
        qmp.call("screendump", filename=str(target))
        checked += 1
        if not visible(gui["read_ppm"](target)):
            streak = 0
            continue
        matches += 1
        streak += 1
        if streak >= 2:
            if not waiting(sample(), document):
                return dict(status="state_changed", checked=checked, matched=matches)
            elapsed = time.monotonic() - started
            if elapsed >= seconds - 5:
                break
            touch(qmp, *CENTER, quick=True)
            return dict(status="pressed", sent_ms=round(elapsed * 1000, 2),
                        checked=checked, matched=matches)
    return dict(status="not_matched", checked=checked, matched=matches)
