#!/usr/bin/env python3
"""Open a local HTTP document, external CSS and JS in the guest Servo renderer.

The guest must have an installed profile or use a test package image with
/pkg/servo.tgz and --servo-fixture. QEMU user networking forwards 10.0.2.2
to the loopback server. Neither HTML rendering nor JS runs on the host.
"""
import argparse
import http.server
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
        if self.path in FILES:
            data = (Path(__file__).parent / "fixtures" / "servo" / self.path[1:]).read_bytes()
            mime = FILES[self.path]
        elif self.path == "/events.html":
            data, mime = INPUT_ONLY_HTML.encode(), "text/html"
        elif self.path == "/input.html":
            data, mime = INPUT_HTML.encode(), "text/html"
        elif self.path.startswith("/result?"):
            data, mime = RESULT_HTML.encode(), "text/html"
        elif self.path in {"/clicked", "/typed", "/submitted", "/scrolled"}:
            data, mime = b"ok", "text/plain"
        else:
            return self.send_error(404)
        self.server.paths.add(self.path)
        self.send_response(200)
        self.send_header("Content-Type", mime + "; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def exercise(qmp, server, args):
    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.13)

    def wait(marker, timeout=45):
        log = ui["wait_for"](args.serial, timeout, lambda text: marker in text, marker)
        assert log.count("UEFI entry reached") == 1
        ui["media"]["parallel"]["helpers"]["check_panic"](log)
        assert "exit=139" not in log

    def enter(text):
        for char in text:
            keys(*KEYS.get(char, (char,)))
        keys("ret")

    def capture(name):
        path = (args.output / (name + ".ppm")).resolve()
        qmp.call("screendump", filename=str(path))
        w, h, pixels = ui["read_ppm"](path)
        assert (w, h) == (1920, 1080)
        # Sample only the central document, excluding the title and spinner.
        return b"".join(pixels[(row*w+370)*3:(row*w+1490)*3]
                        for row in range(240, 868, 2))

    # Staging the verified 106 MiB Servo archive on the first boot can
    # exceed the ordinary workspace timeout on a busy build host.
    wait("gui timings backend=gop", 120)
    keys("ctrl", "alt", "t")
    wait("desktop: workspace terminal pid=")
    time.sleep(1)
    if args.interactive:
        prefix = "--servo-live-fixture " if args.servo_fixture else "--servo-live "
    else:
        prefix = "--servo-fixture " if args.servo_fixture else "servo:"
    base = f"http://10.0.2.2:{server.server_port}"
    form = "/events.html" if args.input_only else "/input.html"
    url = base + (form if args.form_first else "/servo.html")
    enter("bg browser " + prefix + url)
    wait("desktop: workspace browser pid=")
    deadline = time.monotonic() + 155
    next_probe = time.monotonic() + 12
    rgb = b""
    while not args.form_first:
        log = ui["read_serial"](args.serial)
        ui["media"]["parallel"]["helpers"]["check_panic"](log)
        assert "desktop job browser exit=" not in log, log[-1200:]
        # The renderer can spend time starting before the first request.
        # Keep one diagnostic frame, without writing a 6 MiB dump each second.
        now = time.monotonic()
        if not set(FILES) <= server.paths and now < min(next_probe, deadline):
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
    if args.interactive:
        def ready(path, name, color, timeout=80):
            nonlocal rgb
            started = time.monotonic()
            while True:
                time.sleep(1)
                log = ui["read_serial"](args.serial)
                ui["media"]["parallel"]["helpers"]["check_panic"](log)
                assert "desktop job browser exit=" not in log, log[-1200:]
                rgb = capture(name)
                if path in server.paths and rgb.count(bytes.fromhex(color)) > 1000:
                    print(name, path, round(time.monotonic()-started, 1), flush=True)
                    return
                assert time.monotonic() - started < timeout, (name, server.paths, log[-1200:])

        def button(name):
            for down in (True, False):
                qmp.call("input-send-event", events=[
                    {"type": "btn", "data": {"button": name, "down": down}}])
                time.sleep(.2)

        if not args.form_first:
            keys("ctrl", "l")
            enter("servo:" + base + form)
        ready(form, "servo-form", "162643", 155 if args.form_first else 80)
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(pos * 32767 / size)}}
            for axis, pos, size in [("x", 932, 1920), ("y", 550, 1080)]])
        time.sleep(.2)
        button("left")
        ready("/clicked", "servo-click", "244c53")
        for char in "orbita":
            keys(char)
        ready("/typed", "servo-input", "193d43")
        keys("ret")
        ready("/submitted" if args.input_only else "/result?q=orbita", "servo-result", "2e4163")
        button("wheel-down")
        ready("/scrolled", "servo-scroll", "235852")
        action = "submit handler" if args.input_only else "form navigation"
        print(f"Servo pointer, keyboard, {action} and document scrolling passed", flush=True)
    for site in args.site:
        # This probe is intentionally opt-in. A client error page may also
        # change pixels, so it cannot certify a successful public navigation.
        keys("ctrl", "l")
        enter("servo:" + SITES[site])
        started = time.monotonic()
        previous = rgb
        for _ in range(32):
            time.sleep(4)
            log = ui["read_serial"](args.serial)
            ui["media"]["parallel"]["helpers"]["check_panic"](log)
            assert "desktop job browser exit=" not in log, log[-1200:]
            current = capture(site)
            if current != previous:
                rgb = current
                break
        print(site, "elapsed", round(time.monotonic()-started, 1),
              "document changed", rgb != previous, "inspect the screenshot", flush=True)
    keys("ctrl", "w")
    wait("desktop job browser exit=0")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--servo-fixture", action="store_true")
    parser.add_argument("--interactive", action="store_true",
                        help="verify real Servo input, navigation and scrolling")
    parser.add_argument("--form-first", action="store_true",
                        help="start the input test on a fresh browser before any other navigation")
    parser.add_argument("--input-only", action="store_true",
                        help="isolate pointer, typing, submission and scrolling in a single document")
    parser.add_argument("--site", choices=tuple(SITES), default=[], action="append",
                        help="after the local test capture a live public URL for inspection")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    if args.input_only:
        args.form_first = True
    if args.form_first:
        args.interactive = True
    args.output.mkdir(exist_ok=True, parents=True)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        server.paths = set()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
                try:
                    exercise(ui["Qmp"](proc.stdout, proc.stdin), server, args)
                finally:
                    proc.terminate()
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
