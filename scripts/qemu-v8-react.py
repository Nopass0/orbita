#!/usr/bin/env python3
"""Run React's production UMD builds in a real Browser SDK window on Orbita."""
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import re
import threading
import time

from gui_fixture import actions, arguments, changed, gui, run

# npm install --ignore-scripts --prefix target/react-check react@18.3.1 react-dom@18.3.1
SCRIPTS = {
    "/react.js": ("react/umd/react.production.min.js",
                  "d949f1c3687aedadcedac85261865f29b17cd273997e7f6b2bfc53b2f9d4c4dd"),
    "/dom.js": ("react-dom/umd/react-dom.production.min.js",
                "35f4f974f4b2bcd44da73963347f8952e341f83909e4498227d4e26b98f66f0d"),
}
PAGE = b"""<!doctype html><meta charset="utf-8"><title>Counter</title>
<h1>React 18.3.1</h1><p>Press the button to update the counter.</p>
<div id="root"></div><script src="/react.js"></script><script src="/dom.js"></script>
<script>
function Counter() {
  const [value,set] = React.useState(20);
  React.useEffect(() => {fetch('/state/' + value)}, [value]);
  return React.createElement('button', {onClick:()=>set(v=>v+1)}, 'Count: ' + value);
}
ReactDOM.createRoot(document.getElementById('root')).render(React.createElement(Counter));
</script>"""


def assets(root):
    routes = {"/": ("text/html", PAGE)}
    for path, (file, digest) in SCRIPTS.items():
        data = (root / file).read_bytes()
        if sha256(data).hexdigest() != digest:
            raise ValueError(f"{file}: expected React 18.3.1")
        routes[path] = ("text/javascript", data)
    return routes


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path in self.server.routes:
            mime, data = self.server.routes[self.path]
        elif re.fullmatch(r"/state/2[012]", self.path):
            mime, data = "text/plain", b"ok"
        else:
            self.send_error(404)
            return
        self.server.arrivals.append((self.path, time.monotonic()))
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, _, capture, _ = actions(qmp, out, root, verifier, "react")
    httpd = exercise.httpd

    def send(*codes, hold):
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    def wait(marker, timeout=100):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            for path, moment in httpd.arrivals:
                if path == marker:
                    return moment
            log = serial.read_text(errors="replace")
            if any(error in log for error in ("PANIC:", "Exception Type", "exit=139")):
                raise RuntimeError("guest failed before " + marker)
            time.sleep(.2)
        capture("timeout")
        raise TimeoutError(f"{marker}: {httpd.arrivals}")

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    capture("terminal")
    gui["type_console_text"](f"bg browser http://10.0.2.2:{httpd.server_port}/", send)
    key("ret")
    started = wait("/")
    timing = {"request_to_mount_s": round(wait("/state/20", 220) - started, 3)}
    last = capture("20")
    key("tab")
    gui["wait_for_gui_cycles"](serial, 1)
    for count in (21, 22):
        gesture = time.monotonic()
        key("ret")
        elapsed = wait(f"/state/{count}") - gesture
        timing[f"enter_to_{count}_s"] = round(elapsed, 3)
        frame = capture(str(count))
        if not changed(last, frame, (340, 221, 1450, 770)):
            raise ValueError("state advanced but the window did not change")
        last = frame
    key("alt", "f4")
    capture("closed")
    paths = [path for path, _ in httpd.arrivals]
    log = serial.read_text(errors="replace")
    if (paths[0] != "/" or sorted(paths[1:3]) != sorted(SCRIPTS) or
            paths[3:] != ["/state/20", "/state/21", "/state/22"] or
            log.count("UEFI entry reached") != 1 or log.count("desktop: v8 sdk client=") != 1 or
            log.count("desktop: v8 direct image entered") != 1 or
            log.count("desktop: v8 reply committed (direct ORBIMG)") != 1 or
            log.count("desktop job browser exit=0 ") != 1 or
            log.count("desktop: v8 worker stopped exit=125") != 1):
        raise ValueError(f"unexpected script or client lifecycle: {paths}")
    print("V8_REACT_GUEST_PASS", timing, flush=True)
    (out / "results.json").write_text(json.dumps(timing, indent=2) + "\n")


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--umd", type=Path, default=Path("target/react-check/node_modules"))
    opts = parser.parse_args()
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as httpd:
        httpd.routes = assets(opts.umd)
        httpd.arrivals = []
        exercise.httpd = httpd
        server = threading.Thread(target=httpd.serve_forever, daemon=True)
        server.start()
        try:
            run(opts, exercise, cpus=1, memory_mib=1536, network=True)
        finally:
            httpd.shutdown()
            server.join()
