#!/usr/bin/env python3
"""Exercise the separately packaged Browser SDK with private V8 peers in Orbita."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import re
import threading

from gui_fixture import actions, arguments, gui, run

PAGE = b"""<!doctype html><title>Orbita SDK V8</title>
<h1>Browser SDK</h1><p id="out">pending</p>
<script type="module">
import {answer} from './mod.js';
const size = crypto.getRandomValues(new Uint8Array(32)).length;
Promise.resolve(answer).then(x => {
  const marker = 'Native result ' + x + ' / random bytes ' + size;
  document.getElementById('out').textContent = marker;
  console.log(marker);
});
</script>"""
MODULE = b"export const answer = 6n * 7n;"
MARKER = b"Native result 42 / random bytes 32"
PEER = re.compile(r"^desktop: v8 sdk client=(\d+) worker=(\d+) transport=private\r?$", re.M)
FIRST = re.compile(r"^desktop: v8 first reply pid=(\d+) elapsed_ms=(\d+) ticks=\d+ yields=\d+\r?$",
                   re.M)


def receipt(log, label, result):
    """Tie both process IDs to a committed reply and the saved command output."""
    peers, replies = PEER.findall(log), FIRST.findall(log)
    if (len(peers) != 1 or len(replies) != 1 or peers[0][0] == peers[0][1]
            or peers[0][1] != replies[0][0] or log.count("desktop: v8 direct image entered") != 1
            or log.count("desktop: v8 reply committed (direct ORBIMG)") != 1
            or log.count("[app] exit ring3 code=0") != 1
            or any(bad in log for bad in ("V8 terminal", "FAULT:", "PANIC:", "Exception Type"))):
        raise ValueError(f"{label}: missing native client evidence {peers}, {replies}")
    status = b"browser exited with code 0"
    if not result.endswith(status) or not {
        "expression": result == b"42\n\n" + status,
        "document": result.startswith(b"HTTP 200 ") and MARKER in result and b"pending" not in result,
        "console": b"orbita:devtools/console" in result and b"log  " + MARKER in result,
    }.get(label, False):
        raise ValueError(f"{label}: wrong result {result[:225]!r}")
    client, worker = map(int, peers[0])
    return dict(case=label, client=client, worker=worker, first_reply_ms=int(replies[0][1]))


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path not in ("/", "/mod.js"):
            self.send_error(404)
            return
        self.server.requests.append(self.path)
        body, mime = ((PAGE, "text/html") if self.path == "/" else
                      (MODULE, "text/javascript"))
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "v8-client")

    def send(*codes, hold):
        if len(codes) == 1:
            codes = {";": ("semicolon",), "'": ("apostrophe",)}.get(codes[0], codes)
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    capture("terminal")
    records = []
    url = f"http://10.0.2.2:{httpd.server_port}/"
    for label, args in [
            ("expression", ".orbpkg --js -e '6n*7n'"),
            ("document", f" --dump {url}"),
            ("console", f" --devtools console {url}")]:
        cmd = f"run browser{args} > {label}; cat {label}"
        print(cmd, flush=True)
        gui["type_console_text"](cmd, send)
        offset = len(serial.read_bytes())
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1, timeout=220)
        capture(label)
        result = persisted(label)
        print(f"{label} bytes={len(result)} {result[:225]!r}", flush=True)
        log = serial.read_bytes()[offset:].decode(errors="replace")
        records.append(receipt(log, label, result))
    full_log = serial.read_text(errors="replace")
    if (httpd.requests != ["/", "/mod.js"] * 2 or full_log.count("UEFI entry reached") != 1
            or full_log.count("desktop: v8 sdk protocol enabled") != 1
            or len({r[k] for r in records for k in ("client", "worker")}) != 6):
        raise ValueError(f"unexpected requests or peers: {httpd.requests}, {records}")
    (out / "results.json").write_text(json.dumps(records, indent=2) + "\n")
    print("V8_SDK_GUEST_PASS", len(records), flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--cpus", type=int, choices=(1, 2, 4), default=1)
    opts = parser.parse_args()
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as httpd:
        httpd.requests = []
        server = threading.Thread(target=httpd.serve_forever, daemon=True)
        server.start()
        try:
            run(opts, exercise, cpus=opts.cpus, memory_mib=1536, network=True)
        finally:
            httpd.shutdown()
            server.join()
