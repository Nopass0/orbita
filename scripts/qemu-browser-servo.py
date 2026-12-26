#!/usr/bin/env python3
"""Open a local HTTP document, external CSS and JS in the guest Servo renderer.

The guest must have an installed profile or use a test package image with
/pkg/servo.tgz and --servo-fixture. QEMU user networking forwards 10.0.2.2
to the loopback server. Neither HTML rendering nor JS runs on the host.
"""
import argparse
import http.server
import json
import math
import re
from pathlib import Path
import runpy
import subprocess
import threading
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))
KEYS = {**ui["KEYS"], "-": ("minus",), ":": ("shift", "semicolon")}
FILES = {"/servo.html": "text/html", "/servo.css": "text/css",
         "/servo.js": "application/javascript"}
SITES = {"example": "https://example.org/", "example-http": "http://example.org/",
         "google": "https://www.google.com/",
         "youtube": "https://www.youtube.com/"}
FIXTURES = Path(__file__).parent / "fixtures" / "servo"
REPORT_SIZE = b"""
;(() => {
  let last;
  const report = () => {
    const size = innerWidth + 'x' + innerHeight;
    if (size === last) return;
    last = size;
    fetch('/viewport/' + size);
  };
  addEventListener('resize', report);
  report();
})();
"""
INPUT_HTML = """<!doctype html><meta charset="utf-8"><title>Servo input</title>
<style>
  body{background:#162643;color:white;display:grid;place-items:center;margin:0;height:100vh}
  form{width:70%;display:grid;gap:16px;font:20px sans-serif}
  input{height:96px;padding:0 30px;border-radius:20px;background:#28415a;color:white;
        font:38px sans-serif;border:4px solid #374f73}
  input:focus{outline:none;background:#244c53;border-color:#66e2d5}
  output{font:24px sans-serif;color:#a8c7fb;height:32px}
</style>
<form action="/result">
  <label for=q>Type a search and press Enter</label>
  <input name=q id=q autocomplete=off>
  <output id=feedback>Waiting for a click</output>
</form>
<script>
const q=document.querySelector('#q'), feedback=document.querySelector('#feedback');
let expected = [...'orbita'].flatMap(ch => ['keydown:'+ch,'keyup:'+ch]);
let typed = 0, ordered = true;
for(const name of ['keydown', 'keyup']) q.addEventListener(name, event=>{
  if(event.key.length!==1) return;
  ordered = ordered && event.isTrusted && expected[typed] === name+':'+event.key;
  if(++typed === expected.length) fetch(ordered ? '/keys-ok' : '/keys-failed');
});
q.addEventListener('click',()=>{feedback.textContent='Input focused'; fetch('/clicked')});
q.addEventListener('input',()=>{feedback.textContent='Search: '+q.value;
  if(q.value==='orbita'){document.body.style.background='#193d43'; fetch('/typed')}});
</script>"""
INPUT_ONLY_HTML = INPUT_HTML + """
<script>
document.querySelector('form').addEventListener('submit',event=>{
  event.preventDefault();
  if (q.value!=='orbita') return;
  document.querySelector('form').style.position='fixed';
  document.body.style.height='220vh';
  document.body.style.background='#2e4163';
  feedback.textContent='Submitted: '+q.value;
  fetch('/submitted');
  addEventListener('scroll',()=>{ if(scrollY>0){
    feedback.textContent='Scrolled '+Math.round(scrollY)+' px';
    document.body.style.background='#235852';
    fetch('/scrolled');
  }}, {once:true});
});
</script>"""
RESULT_HTML = """<!doctype html><meta charset="utf-8"><title>Servo result</title>
<style>
  body{background:#2e4163;color:white;display:grid;place-items:center;margin:0;height:220vh}
  main{position:fixed;inset:0;display:grid;place-items:center;font:48px sans-serif}
</style>
<main>Search result</main>
<script>
const card=document.querySelector('main');
card.textContent='Search: '+new URLSearchParams(location.search).get('q');
addEventListener('scroll',()=>{ if(scrollY>0){
  card.textContent='Scrolled · '+Math.round(scrollY)+' px';
  document.body.style.background='#235852';
  fetch('/scrolled');
}}, {once:true});
</script>"""


class Site(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        media = getattr(self.server, "media", False)
        response = 200
        extent = None
        if self.path in FILES:
            data = (FIXTURES / self.path[1:]).read_bytes()
            mime = FILES[self.path]
            if self.path == "/servo.js" and self.server.resize:
                data += REPORT_SIZE
            if self.path == "/servo.html":
                self.server.loads += 1
        elif media and self.path in {"/browser-media.html", "/browser-media.html?steps"}:
            data, mime = (FIXTURES / "browser-media.html").read_bytes(), "text/html"
        elif media and self.path == "/orbit.webm":
            data, mime = (FIXTURES / "orbit.webm").read_bytes(), "video/webm"
            if request := self.headers.get("Range"):
                match = re.fullmatch(r"bytes=([0-9]{1,9})-([0-9]{0,9})", request)
                if not match:
                    return self.send_error(416)
                start = int(match[1])
                stop = min(len(data), int(match[2]) + 1 if match[2] else len(data))
                if not start < stop:
                    return self.send_error(416)
                response = 206
                extent = f"bytes {start}-{stop - 1}/{len(data)}"
                data = data[start:stop]
        elif media and self.path in {"/playback/playing", "/playback/advancing",
                                     "/playback/paused", "/playback/advanced",
                                     "/playback/ended", "/playback/error"}:
            data, mime = b"ok", "text/plain"
        elif media and re.fullmatch(r"/clock/[-0-9NaInfity]{1,96}", self.path):
            data, mime = b"ok", "text/plain"
        elif self.path.startswith("/viewport/") and self.server.resize:
            w, sep, h = self.path.removeprefix("/viewport/").partition("x")
            if not (sep and w.isdecimal() and h.isdecimal() and max(len(w), len(h)) <= 5):
                return self.send_error(400)
            self.server.sizes.append((int(w), int(h)))
            data, mime = b"ok", "text/plain"
        elif self.path == "/recover.html":
            data, mime = (b"<!doctype html><title>Orbita</title><h1>Orbita engine</h1>"
                          b"<p>Local rendering is ready.</p><script>fetch('/recovered')</script>"), "text/html"
        elif self.path == "/events.html":
            data, mime = INPUT_ONLY_HTML.encode(), "text/html"
        elif self.path == "/input.html":
            data, mime = INPUT_HTML.encode(), "text/html"
        elif self.path.startswith("/result?"):
            data, mime = RESULT_HTML.encode(), "text/html"
        elif self.path in {"/clicked", "/typed", "/submitted", "/scrolled",
                           "/keys-ok", "/keys-failed", "/recovered"}:
            data, mime = b"ok", "text/plain"
        else:
            return self.send_error(404)
        if hasattr(self.server, "received"):
            self.server.received[self.path] = time.monotonic()
        self.server.paths.add(self.path)
        self.send_response(response)
        if mime == "video/webm":
            self.send_header("Accept-Ranges", "bytes")
            if extent:
                self.send_header("Content-Range", extent)
        self.send_header("Content-Type", mime if mime == "video/webm" else mime + "; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def clip_frame(crop):
    """Reject the solid poster, start button and any blank player frame.

    The decoded local clip is a textured scene. Its sampled area has more
    than 20,000 distinct colours at 100%, vs under 200 with the start button.
    """
    return (len(crop) >= 3 * 2048
            and crop.count(bytes.fromhex("172945")) * 6 < len(crop)
            and len({crop[i:i+3] for i in range(0, len(crop), 3)}) >= 2048)


def clip_tones(samples):
    """Detect several notes from orbit.webm in 48 kHz stereo AC97 samples."""
    # 100 ms of the left channel at 12 kHz. Goertzel measures the expected
    # notes directly; unrelated samples, silence and a lone click do not pass.
    coefficients = {hz: 2 * math.cos(2 * math.pi * hz / 12000)
                    for hz in (294, 440, 554, 660, 247)}
    detected = set()
    for offset in range(0, len(samples) - 9600 + 1, 9600):
        mono = samples[offset:offset+9600:8]
        energy = sum(x*x for x in mono)
        if energy < len(mono) * 32**2:
            continue
        for hz, coefficient in coefficients.items():
            a = b = 0.
            for value in mono:
                a, b = value + coefficient*a - b, a
            power = a*a + b*b - coefficient*a*b
            if power > energy * len(mono) * .035:
                detected.add(hz)
    return sorted(detected)


def exercise(qmp, server, args):
    display = tuple(map(int, args.resolution.split("x")))
    scale = 1 if display == (1920, 1080) else 1.5
    center_x = display[0] // 2 - round(28 * scale)
    center_y = display[1] // 2 + round(11 * scale)
    diagnostic = "browser: navigation delivered="

    def frames(log):
        return log.count("browser: surface ")

    def keys(*codes):
        started = time.monotonic()
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.13)
        return started

    def wait(marker, timeout=45):
        log = ui["wait_for"](args.serial, timeout, lambda text: marker in text, marker)
        assert log.count("UEFI entry reached") == 1
        ui["media"]["parallel"]["helpers"]["check_panic"](log)
        assert "exit=139" not in log

    def enter(text):
        for char in text:
            keys(*KEYS.get(char, (char,)))
        return keys("ret")

    def move(x, y):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(pos * 32767 / size)}}
            for axis, pos, size in [("x", x, display[0]), ("y", y, display[1])]])
        time.sleep(.2)

    def button(name):
        started = time.monotonic()
        for down in (True, False):
            qmp.call("input-send-event", events=[
                {"type": "btn", "data": {"button": name, "down": down}}])
            time.sleep(.2)
        return started

    def screen(name):
        path = (args.output / (name + ".ppm")).resolve()
        qmp.call("screendump", filename=str(path))
        w, h, pixels = ui["read_ppm"](path)
        assert (w, h) == display, ((w, h), display)
        return w, h, pixels

    def capture(name):
        w, _, pixels = screen(name)
        # Sample only the central document, excluding the title and spinner.
        dx, dy = round(555 * scale), round(310 * scale)
        return b"".join(pixels[(row*w+center_x-dx)*3:(row*w+center_x+dx)*3]
                        for row in range(center_y-dy, center_y+dy, 2))

    # Staging the verified 106 MiB Servo archive on the first boot can
    # exceed the ordinary workspace timeout on a busy build host.
    wait("gui timings backend=gop", 120)
    keys("ctrl", "alt", "t")
    wait("desktop: builtin terminal opened window=")
    time.sleep(1)
    if args.media or args.missing_profile:
        prefix = "--servo-live-media-fixture " if args.servo_fixture else "--servo-live-media "
    elif (args.interactive or args.live or args.resize) and not args.menu:
        prefix = "--servo-live-fixture " if args.servo_fixture else "--servo-live "
    else:
        prefix = "--servo-fixture " if args.servo_fixture else "servo:"
    base = f"http://10.0.2.2:{server.server_port}"
    form = "/events.html" if args.input_only else "/input.html"
    url = SITES[args.start_site] if args.start_site else base + (form if args.form_first else "/servo.html")
    if args.missing_profile:
        url = base + "/recover.html"
    launched = enter("bg browser " + prefix + url)
    wait("desktop: workspace browser pid=")
    if args.missing_profile:
        # Deliberately boot a base-only image without servo-media.tgz. No
        # document request or automatic engine downgrade before selection.
        wait("browser: profile unavailable")
        wait("browser: navigation delivered=false")
        time.sleep(.8)
        prior = capture("unavailable")
        assert not server.paths, server.paths
        move(center_x + round(404 * scale), center_y - round(380 * scale))
        button("left")
        keys("ret")
        until = time.monotonic()+20
        while "/recovered" not in server.paths and time.monotonic() < until:
            time.sleep(.15)
        time.sleep(.4)
        assert {"/recover.html", "/recovered"} <= server.paths, server.paths
        assert ui["changed"](prior, capture("recovered")) > 1000
        keys("ctrl", "w")
        wait("desktop job browser exit=0")
        print("Missing media profile stayed offline until Orbita was selected", flush=True)
        return
    deadline = time.monotonic() + 155
    next_probe = time.monotonic() + 12
    rgb = capture("starting") if args.start_site else b""
    while not args.form_first and not args.start_site:
        log = ui["read_serial"](args.serial)
        ui["media"]["parallel"]["helpers"]["check_panic"](log)
        assert "desktop job browser exit=" not in log, log[-1200:]
        # The renderer can spend time starting before the first request.
        # Keep one diagnostic frame, without writing a 6 MiB dump each second.
        now = time.monotonic()
        waiting = not set(FILES) <= server.paths or (args.servo_fixture and diagnostic not in log)
        if waiting and now < min(next_probe, deadline):
            time.sleep(.5)
            continue
        rgb = capture("servo")
        next_probe = time.monotonic() + 15
        # External CSS paints the background and the card. The output switches
        # from orange to green exclusively in the external JS load handler.
        colors = {s: rgb.count(bytes.fromhex(s)) for s in ("101c34", "1b3154", "50bd79")}
        if set(FILES) <= server.paths and min(colors.values()) > 1000:
            print("Servo UI received HTML, CSS, JS and painted the JS result", colors, flush=True)
            break
        assert time.monotonic() < deadline, (server.paths, colors, log[-1200:])
        time.sleep(1)
    if args.menu:
        # Begin with a one-shot surface. Select interactive Servo in the
        # trusted engine picker and use only ordinary addresses thereafter.
        assert server.loads == 1
        move(center_x + round(404 * scale), center_y - round(380 * scale))
        button("left")
        time.sleep(.5)
        capture("engine-picker")
        keys("down")
        keys("ret")
        if args.servo_fixture:
            wait("browser: surface ", 160)
        deadline = time.monotonic() + 160
        while time.monotonic() < deadline:
            time.sleep(.5)
            if server.loads == 2 and capture("engine-live").count(bytes.fromhex("50bd79")) > 1000:
                break
        else:
            raise AssertionError(("Engine picker did not start live Servo", server.loads))
        move(center_x + round(404 * scale), center_y - round(380 * scale))
        button("left")
        time.sleep(.5)
        capture("engine-selected")
        keys("esc")
        print("Browser engine picker started an interactive session", flush=True)
    if args.resize:
        seen = 0

        def verify_size(name, expected):
            nonlocal seen
            # Compare JS dimensions with the real background on the GOP
            # display, accounting for the shared 1920x1080 renderer cap.
            since = time.monotonic()
            measured = None
            while time.monotonic() - since < 85:
                time.sleep(1)
                log = ui["read_serial"](args.serial)
                ui["media"]["parallel"]["helpers"]["check_panic"](log)
                assert "desktop job browser exit=" not in log, log[-1200:]
                if not server.sizes or not expected(*server.sizes[-1]):
                    continue
                # Avoid writing 15 MiB per poll when the renderer has only
                # resized the DOM so far and the earlier frame is still up.
                if args.servo_fixture and frames(log) <= seen:
                    continue
                width, height, image = screen(name)
                marker = bytes.fromhex("101c34") * 8
                rows = []
                for y in range(height):
                    row = image[y*width*3:(y+1)*width*3]
                    start, end = row.find(marker), row.rfind(marker)
                    if start != -1 and end-start > 240:
                        rows.append((y, (end + len(marker) - start) // 3))
                if not rows:
                    continue
                measured = max(w for _, w in rows), rows[-1][0] - rows[0][0] + 1
                css = server.sizes[-1]
                fit = min(1., 1920 / measured[0], 1080 / measured[1])
                if all(abs(a-b*fit) <= 1 for a, b in zip(css, measured)):
                    seen = frames(log)
                    print(name, "inner", css, "painted", measured,
                          "seconds", round(time.monotonic()-since, 1), flush=True)
                    return css
            screen(name)
            raise AssertionError((name, server.sizes, measured))

        original = verify_size("servo-native", lambda w, h:
                               960 < w / scale < 1400 and 570 < h / scale <= 760)
        keys("f11")
        wide = verify_size("servo-max", lambda w, h: w == 1920 and 640 <= h <= 1080)
        keys("f12")
        verify_size("servo-inspector", lambda w, h: (w, h) not in (wide, original))
        keys("f12")
        verify_size("servo-restored-inspector", lambda w, h: (w, h) == wide)
        keys("f11")
        verify_size("servo-restored", lambda w, h: (w, h) == original)
        assert server.loads == 1, "resizing replayed the page navigation"
        rgb = capture("servo")
    if args.interactive:
        seen = 0 if args.form_first else frames(ui["read_serial"](args.serial))

        observations = []

        def ready(path, name, color, started, timeout=80):
            nonlocal rgb, seen
            next_probe = started + 12
            while True:
                time.sleep(.05 if args.benchmark_input else .5)
                log = ui["read_serial"](args.serial)
                ui["media"]["parallel"]["helpers"]["check_panic"](log)
                assert "desktop job browser exit=" not in log, log[-1200:]
                received = server.received.get(path, 0)
                waiting = received < started or (args.servo_fixture and frames(log) <= seen)
                if waiting and time.monotonic() < min(next_probe, started + timeout):
                    continue
                rgb = capture(name)
                next_probe = time.monotonic() + 12
                if received >= started and rgb.count(bytes.fromhex(color)) > 1000:
                    seen = frames(log)
                    end = time.monotonic()
                    observation = {"event": name, "pass": iteration + 1,
                                   "request_ms": round(1000*(received-started)),
                                   "visible_ms": round(1000*(end-started))}
                    observations.append(observation)
                    print("Servo timing", json.dumps(observation), flush=True)
                    return
                assert time.monotonic() - started < timeout, (name, server.paths, log[-1200:])

        for iteration in range(args.benchmark_input or 1):
            if iteration or not args.form_first:
                keys("ctrl", "l")
                launched = enter(base + form)
            ready(form, "servo-form", "162643", launched, 180 if args.form_first else 80)
            move(center_x - round(155 * scale), center_y)
            ready("/clicked", "servo-click", "244c53", button("left"))
            first = time.monotonic()
            for char in "orbita":
                last = keys(char)
            ready("/typed", "servo-input", "193d43", last)
            observations[-1]["burst_ms"] = round(1000*(time.monotonic()-first))
            if args.benchmark_input:
                until = time.monotonic()+3
                while (max(server.received.get("/keys-ok", 0),
                           server.received.get("/keys-failed", 0)) < first
                       and time.monotonic() < until):
                    time.sleep(.05)
                observations[-1]["trusted_order"] = server.received.get("/keys-ok", 0) >= first
            ready("/submitted" if args.input_only else "/result?q=orbita", "servo-result",
                  "2e4163", keys("ret"))
            ready("/scrolled", "servo-scroll", "235852", button("wheel-down"))
            if args.benchmark_input:
                (args.output / "input-timings.json").write_text(
                    json.dumps(observations, indent=2) + "\n", encoding="utf-8")
        action = "submit handler" if args.input_only else "form navigation"
        if args.benchmark_input:
            assert all(row.get("trusted_order", True) for row in observations), (
                "Trusted key order not confirmed", observations)
        print(f"Servo pointer, keyboard, {action} and document scrolling passed", flush=True)
    if args.media and not args.start_site:
        prior = ui["read_serial"](args.serial).count(diagnostic)
        keys("ctrl", "l")
        media_path = "/browser-media.html?steps" if args.steps else "/browser-media.html"
        enter(base + media_path)
        until = time.monotonic() + 85
        while time.monotonic() < until:
            time.sleep(.8)
            log = ui["read_serial"](args.serial)
            ui["media"]["parallel"]["helpers"]["check_panic"](log)
            if args.servo_fixture and log.count(diagnostic) <= prior:
                continue
            if media_path in server.paths:
                rgb = capture("webm-ready")
                if rgb.count(bytes.fromhex("172945")) > 1000:
                    break
        else:
            raise AssertionError(("Servo media page unavailable", sorted(server.paths), log[-900:]))
        move(center_x, center_y)
        if args.audio:
            args.wave_start = args.wave.stat().st_size
        button("left")
        move(center_x - round(420 * scale), center_y)
        started = time.monotonic()
        initial = None
        different = False
        next_screen = started + 3
        while time.monotonic() - started < 125:
            time.sleep(.6)
            log = ui["read_serial"](args.serial)
            ui["media"]["parallel"]["helpers"]["check_panic"](log)
            if "/playback/error" in server.paths or "desktop job browser exit=" in log:
                break
            if "/playback/playing" not in server.paths or time.monotonic() < next_screen:
                continue
            if args.steps:
                step = "paused" if initial is None else "advanced"
                if "/playback/" + step not in server.paths:
                    continue
            next_screen = time.monotonic() + 1
            name = "webm-first" if initial is None else "webm-next"
            w, _, raw = screen(name)
            # Only compare video content. Exclude controls, cursor, panel,
            # status labels and all pixels outside the video rectangle.
            dx, dy = round(270 * scale), round(135 * scale)
            clip = b"".join(raw[(y*w + center_x - dx)*3:(y*w + center_x + dx)*3]
                            for y in range(center_y - dy, center_y + dy, 3))
            if not clip_frame(clip):
                continue
            if initial is None:
                initial = clip
                print("WebM initial decoded frame", round(time.monotonic()-started, 1), flush=True)
                if args.steps:
                    move(center_x, center_y)
                    button("left")
                    move(center_x - round(420 * scale), center_y)
            elif ui["changed"](initial, clip) > 1000:
                different = True
            if ((different or not args.motion) and "/playback/advancing" in server.paths
                    and time.monotonic()-started > 4):
                break
        if args.audio:
            args.wave_end = args.wave.stat().st_size
        reports = sorted(p for p in server.paths if p.startswith(("/playback/", "/clock/")))
        print("WebM decoded frame", initial is not None, "changed frames", different,
              "reports", reports, flush=True)
        capture("webm-final")
        assert initial and {"/orbit.webm", "/playback/advancing", "/playback/playing"} <= server.paths, (
            "Expected a decoded 160x90 WebM with advancing media time", reports, log[-1000:])
        if args.motion:
            assert different, ("Expected two distinct decoded frames", reports, log[-1000:])
    sites = ([args.start_site] if args.start_site else []) + args.site
    for index, site in enumerate(sites):
        # This probe is intentionally opt-in. A client error page may also
        # change pixels, so it cannot certify a successful public navigation.
        first = args.start_site and index == 0
        prior = 0 if first else ui["read_serial"](args.serial).count(diagnostic)
        if not first:
            keys("ctrl", "l")
            live = args.interactive or args.live or args.media or args.resize or args.menu
            enter(("" if live else "servo:") + SITES[site])
        started = time.monotonic()
        previous = rgb
        while time.monotonic() - started < (217 if first else 170):
            time.sleep(1 if args.servo_fixture else 4)
            log = ui["read_serial"](args.serial)
            ui["media"]["parallel"]["helpers"]["check_panic"](log)
            assert "desktop job browser exit=" not in log, log[-1200:]
            if args.servo_fixture and log.count(diagnostic) <= prior:
                continue
            if args.servo_fixture:
                # The worker logs submission before the UI consumes the
                # response. Let the desktop finish replacing its loading view.
                time.sleep(.6)
            current = capture(site)
            if current != previous and (args.servo_fixture or not first or time.monotonic() - started > 16):
                rgb = current
                break
        else:
            capture(site)
            if args.servo_fixture and log.count(diagnostic) <= prior:
                raise AssertionError(("Servo navigation did not finish", site, log[-1200:]))
        print(site, "elapsed", round(time.monotonic()-started, 1),
              "document changed", rgb != previous, "inspect the screenshot", flush=True)
    keys("ctrl", "w")
    wait("desktop job browser exit=0")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--servo-fixture", action="store_true")
    parser.add_argument("--menu", action="store_true",
                        help="select interactive Servo in the Orbita engine picker")
    parser.add_argument("--media", action="store_true",
                        help="use the servo-media profile and probe a clicked local WebM")
    parser.add_argument("--motion", action="store_true",
                        help="also require two different decoded WebM frames in the guest")
    parser.add_argument("--steps", action="store_true",
                        help="require distinct paused WebM frames with a click to resume")
    parser.add_argument("--missing-profile", action="store_true",
                        help="switch to Orbita after the optional media profile fails to open")
    parser.add_argument("--audio", action="store_true",
                        help="require emulated AC97 output containing the WebM tones")
    parser.add_argument("--resolution", choices=("1920x1080", "3440x1440"), default="1920x1080")
    parser.add_argument("--live", action="store_true", help="use a live session without requiring the input test")
    parser.add_argument("--resize", action="store_true",
                        help="compare innerWidth and innerHeight with actual pixels across F11 and F12")
    parser.add_argument("--start-site", choices=tuple(SITES),
                        help="open a public URL directly in a fresh browser for manual inspection")
    parser.add_argument("--interactive", action="store_true",
                        help="verify real Servo input, navigation and scrolling")
    parser.add_argument("--form-first", action="store_true",
                        help="start the input test on a fresh browser before any other navigation")
    parser.add_argument("--benchmark-input", type=int, choices=range(1, 6), metavar="N",
                        help="measure 1–5 form runs and verify ordered trusted keyboard events")
    parser.add_argument("--input-only", action="store_true",
                        help="isolate pointer, typing, submission and scrolling in a single document")
    parser.add_argument("--site", choices=tuple(SITES), default=[], action="append",
                        help="after the local test capture a live public URL for inspection")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    if args.steps:
        args.media = args.motion = True
    if args.input_only or args.benchmark_input:
        args.form_first = True
    if args.form_first:
        args.interactive = True
    if args.missing_profile and (not args.servo_fixture or args.interactive or args.live
                                 or args.menu or args.media or args.resize or args.start_site or args.site):
        parser.error("--missing-profile needs a standalone --servo-fixture run without servo-media.tgz")
    if args.menu and (args.start_site or args.form_first or args.resize or args.media):
        parser.error("--menu requires the local one-shot Servo demo")
    if (args.audio or args.motion) and (not args.media or args.start_site):
        parser.error("--audio and --motion require the local --media test")
    if args.start_site and (args.interactive or args.resize):
        parser.error("--start-site skips local checks and cannot be combined with them")
    if args.form_first and args.resize:
        parser.error("--resize requires the local CSS/JS page before the input form")
    args.output.mkdir(exist_ok=True, parents=True)
    if args.audio:
        args.wave = args.output / "servo-line-out.wav"
        args.qemu.extend(["-audiodev", f"wav,id=web,path={args.wave},out.frequency=48000",
                          "-device", "AC97,audiodev=web"])
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        server.paths = set()
        server.received = {}
        server.media = args.media
        server.resize = args.resize
        server.sizes = []
        server.loads = 0
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
                try:
                    qmp = ui["Qmp"](proc.stdout, proc.stdin)
                    exercise(qmp, server, args)
                    if args.audio:
                        qmp.call("quit")
                        proc.wait(timeout=10)
                        window = args.wave_start, args.wave_end
                        ui["media"]["check_wave"](args.wave, window)
                        tones = clip_tones(ui["media"]["sample_window"](args.wave, window))
                        print("WebM AC97 tone matches (Hz)", tones, flush=True)
                        assert len(tones) >= 2, "WebM tones not detected in AC97 line-out"
                finally:
                    proc.terminate()
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
