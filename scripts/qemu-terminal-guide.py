#!/usr/bin/env python3
"""Exercise terminal pages, tables and saved transcripts on a disposable guest disk.

--download uses one loopback HTTP fixture accessible from QEMU user networking.
No file, executable, or download from outside the test environment is used.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import re
import runpy
import subprocess
import threading

from gui_fixture import actions, arguments, changed, gui, run

mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
BODY = bytes(range(256)) * 256
HALF = len(BODY) // 2


class File(BaseHTTPRequestHandler):
    """Pause between two halves so an actual progress frame can be captured."""
    def do_GET(self):
        if self.path != "/test":
            self.send_error(404)
            return
        self.server.paths.append(self.path)
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(BODY)))
        self.end_headers()
        self.wfile.write(BODY[:HALF])
        self.wfile.flush()
        self.server.ready.set()
        if self.server.release.wait(40):
            self.wfile.write(BODY[HALF:])


def require(value, detail):
    if not value:
        raise RuntimeError(detail)


def exercise(qmp, out, root, verifier, *, portrait, server):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "terminal")

    def command(line):
        def send(*codes, hold):
            special = {"|": ("shift", "backslash"), ";": ("semicolon",)}
            codes = special.get(codes[0], codes) if len(codes) == 1 else codes
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](line, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1)

    if portrait:
        phone = mobile["Phone"](qmp, out, root)
        mobile["developer_page"](phone, enable=True, prefix="terminal-")
        phone.tap(175, 298)
        difference = mobile["fraction"]
        text = (10, 147, 460, 385)

        def capture(name):
            phone.settle(2)
            return phone.frame("terminal-" + name)
    else:
        gui["wait_ready"](serial, "software", 120)
        key("ctrl", "alt", "t")
        difference = changed
        text = (440, 188, 1450, 517)

    entry = capture("entry")
    if server is not None:
        command(f"download http://10.0.2.2:{server.server_port}/test sample.bin")
        require(server.ready.wait(30), "guest did not request the local file")
        try:
            live = capture("progress")
            require(difference(entry, live, text) > 0.001, "no terminal response")
            result = subprocess.run([verifier, "read", root / "disk.img",
                                     "/home/user/Загрузки/sample.bin"],
                                    check=False, capture_output=True, timeout=5)
            require(result.returncode == 3, "partial file published or verification failed")
        finally:
            server.release.set()
        persisted("Загрузки/sample.bin", BODY)
        capture("complete")
        require(server.paths == ["/test"], "duplicate connection")
    else:
        if portrait:
            require(mobile["terminal_content"](entry), "missing mobile terminal")
            phone.tap(76, 123)
        else:
            key("f1")
        first = capture("first")
        require(difference(entry, first, text) > 0.01, "help absent")
        key("alt", "right")
        second = capture("second")
        require(difference(first, second, text) > 0.01, "page did not change")
        key("alt", "left")
        returned = capture("return")
        require(difference(first, returned, text) < 0.01, "previous page not recovered")
        key("esc")
        command("help fetch")
        hits = capture("search")
        # Existing help remains selectable above the appended search results.
        bottom = (10, 378, 460, 533) if portrait else (440, 419, 1450, 735)
        require(difference(first, hits, bottom) > 0.005, "search output absent")
        command("clear")
        command("ps")
        table = capture("processes")
        require(difference(hits, table, text) > 0.01, "process table absent")
        # A script redirect must contain the full catalogue, even after the UI
        # has displayed just one page. Same test on the phone and desktop.
        command("echo help > run.sh")
        persisted("run.sh")
        command("sh run.sh > manual")
        data = persisted("manual")
        pages = re.findall(rb"(?m)^\[(\d+)/(\d+)\]  ", data)
        require(len(pages) >= 10 and all(int(i) == n and int(k) == len(pages)
                for n, (i, k) in enumerate(pages, 1)), "incomplete script output")
        require(b"fetch save FILE" in data and b"Files and folders" in data
                and b"download URL NAME" not in data, "wrong help surface")
        command("echo a,b | table -s , > result")
        require(persisted("result").rstrip(b"\n") == b"a  b", "table pipe failed")
        capture("script")
    mobile["verify_boot"](serial.read_text(errors="replace"))
    print("TERMINAL_DOWNLOAD_PASS" if server else "TERMINAL_GUIDE_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--phone", action="store_true", help="use the 480x1040 phone image")
    parser.add_argument("--download", action="store_true", help="test one local HTTP transfer")
    args = parser.parse_args()
    if not args.verifier.is_file():
        parser.error("build gui_workflow_disk first")
    server = None
    if args.download:
        server = ThreadingHTTPServer(("127.0.0.1", 0), File)
        server.ready = threading.Event()
        server.release = threading.Event()
        server.paths = []
        threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        run(args, lambda *ctx: exercise(*ctx, portrait=args.phone, server=server),
            cpus=2, portrait=args.phone, network=args.download)
    finally:
        if server is not None:
            server.release.set()
            server.shutdown()
            server.server_close()
