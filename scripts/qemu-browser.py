#!/usr/bin/env python3
"""Exercise the real guest browser against an isolated host web server."""
import argparse
import http.server
from pathlib import Path
import runpy
import subprocess
import threading
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))
ROOT = Path(__file__).resolve().parent.parent
INDEX = """<!doctype html><html lang=ru><meta charset=utf-8>
<title>Путевой журнал</title>
<link rel="stylesheet" href="/journal.css">
<a href="/hidden" class="off" style="display:block">Hidden link</a>
<a href="/private" style="visibility:hidden">Invisible link</a>
<h1>Путевой журнал</h1>
<p>АЛЬПЫ  ·  ВЫПУСК 01</p>
<img src="/alpine.png" alt="Вечер в горах">
<h2>Выше облаков</h2>
<p>К вечеру ветер стих. За последним перевалом открылось озеро, а вдоль берега
тянулась узкая тропа к нашему приюту.</p>
<a href="/route">Открыть маршрут</a>
</html>"""
ROUTE = """<!doctype html><html lang=ru><meta charset=utf-8>
<title>Маршрут</title><h1>Дорога к озеру</h1>
<p>Поход займёт четыре часа. Первая остановка у старого моста.</p>
<ul><li>Станция</li><li>Перевал</li><li>Озеро</li></ul>
<a href="/">Вернуться к журналу</a></html>"""


REACT = """<!doctype html><html><head><title>React</title></head>
<body><div id="root"></div>
<script src="/react.js"></script><script src="/react-dom.js"></script>
<script>
const e = React.createElement;
function Journal() {
  const [n, setN] = React.useState(6);
  async function load(event) {
    event.preventDefault();
    const response = await fetch('/counter');
    const data = await response.json();
    setN(value => value * data.factor);
  }
  return e('main', null, e('h1', null, 'React · ' + React.version),
    e('p', null, 'Журнал Орбиты'),
    n === 6 ? e('a', {href: '/cancelled', onClick:load}, 'Загрузить выпуск')
            : e('a', {href: '/mounted-' + n}, 'Открыть выпуск ' + n));
}
const root = ReactDOM.createRoot(document.getElementById('root'));
root.render(e(Journal));
</script></body></html>"""


class Site(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.paths.append(self.path)
        path = self.path
        if path == "/movie.mp4":
            body = (ROOT / "apps/video/assets/orbit.mp4").read_bytes()
            mime = "video/mp4"
        elif path == "/react":
            body, mime = REACT.encode(), "text/html"
        elif path == "/journal.css":
            body, mime = b".off, #gone { display: none !important }", "text/css"
        elif path == "/counter":
            body, mime = b'{"factor":7}', "application/json"
        elif path in ("/react.js", "/react-dom.js") and self.server.react:
            library = path[1:-3]
            body = (self.server.react / library / "umd" / f"{library}.production.min.js").read_bytes()
            mime = "application/javascript"
        elif path == "/alpine.png":
            body = (ROOT / "assets/wallpapers/previews/alpine.png").read_bytes()
            mime = "image/png"
        else:
            body = (ROUTE if path == "/route" else INDEX).encode()
            mime = "text/html; charset=utf-8"
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        if path in ("/journal.css", "/alpine.png"):
            self.send_header("Cache-Control", "public, max-age=120")
        self.end_headers()
        self.wfile.write(body)


def exercise(qmp, server, serial, out):
    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.135)

    def enter(text):
        for c in text:
            keys(*ui["KEYS"].get(c, ("shift", "semicolon") if c == ":" else (c,)))
        keys("ret")

    def wait(marker):
        return ui["wait_for"](serial, 35, lambda log: marker in log, marker)

    def shot(name):
        time.sleep(.95)
        path = (out / (name + ".ppm")).resolve()
        qmp.call("screendump", filename=str(path))
        w, h, rgb = ui["read_ppm"](path)
        assert (w, h) == (1920, 1080)
        return b"".join(rgb[(row*w+440)*3:(row*w+1440)*3] for row in range(205, 790))

    def received(path, name):
        until = time.monotonic() + 20
        while path not in server.paths and time.monotonic() < until:
            ui["media"]["parallel"]["helpers"]["check_panic"](ui["read_serial"](serial))
            time.sleep(.2)
        frame = shot(name)
        assert path in server.paths, (path, server.paths)
        return frame

    wait("gui timings backend=gop")
    keys("ctrl", "alt", "t")
    wait("desktop: workspace terminal pid=")
    time.sleep(.7)
    enter(f"bg browser http://10.0.2.2:{server.server_port}/")
    wait("desktop: workspace browser pid=")
    first = received("/alpine.png", "reader")
    assert "/journal.css" in server.paths, "linked CSS did not load"
    keys("f12")
    panel = shot("inspector")
    assert ui["changed"](first, panel) > 3000, "F12 did not open the inspector"
    keys("f12")
    time.sleep(.6)
    keys("tab")
    keys("ret")
    second = received("/route", "route")
    assert not set(server.paths).intersection(("/hidden", "/private")), "CSS-hidden links received focus"
    assert ui["changed"](first, second) > 3000, "link did not change document"
    keys("alt", "left")
    third = shot("back")
    assert ui["changed"](third, second) > 3000, "Back did not change document"
    assert server.paths.count("/journal.css") == 1, "fresh stylesheet was reloaded"
    keys("ctrl", "d")
    time.sleep(.5)
    keys("ctrl", "b")
    fourth = shot("bookmarks")
    assert ui["changed"](third, fourth) > 3000, "bookmarks did not open"
    if server.react:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/react")
        received("/react-dom.js", "react-initial")
        initial = shot("react")
        keys("tab")
        keys("ret")
        counter = received("/counter", "react-state")
        assert "/cancelled" not in server.paths, "preventDefault did not stop navigation"
        assert ui["changed"](initial, counter) > 300, "setState did not redraw the link"
        keys("tab")
        keys("ret")
        received("/mounted-42", "mounted")
        print("ReactDOM click, preventDefault, fetch, JSON, setState and updated navigation passed")
    if server.video:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/movie.mp4")
        received("/movie.mp4", "movie")
        time.sleep(2)
        shot("download")
        keys("tab")
        keys("ret")
        time.sleep(2)
        shot("movie-window")
        wait("desktop: native window opened video pid=")
        keys("ctrl", "w")
        wait("desktop job video exit=0")
        time.sleep(.7)
    keys("ctrl", "w")
    log = wait("desktop job browser exit=0")
    assert log.count("UEFI entry reached") == 1 and "exit=139" not in log
    print("browser HTTP, PNG, link, Back, bookmarks and close passed", server.paths)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--react", type=Path, help="node_modules containing React and ReactDOM 18")
    parser.add_argument("--video", action="store_true", help="exercise MP4 handoff to the player")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        server.paths = []
        server.react = args.react
        server.video = args.video
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
                try:
                    exercise(ui["Qmp"](proc.stdout, proc.stdin), server, args.serial, args.output)
                finally:
                    proc.terminate()
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
