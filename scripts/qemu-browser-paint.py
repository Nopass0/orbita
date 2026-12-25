#!/usr/bin/env python3
"""Measure the first styled article and its JavaScript update in the guest."""
import argparse
import http.server
import json
from pathlib import Path
import runpy
import subprocess
import threading
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))
PAPER = ("126561", "31517e", "824451", "285840", "754e36")
ACTIVE = "8247ac"


def article(index):
    paper = PAPER[index % len(PAPER)]
    return f"""<!doctype html><meta charset=utf-8>
<title>Путевой журнал · {index + 1}</title>
<style>
body {{background:#f5f7f4;color:#142c39}}
main {{max-width:854px;margin:0 auto;padding:24px}}
section {{background:#{paper};color:white;padding:28px;border-radius:20px}}
h1 {{font-size:36px}} h2 {{font-size:28px}} p {{font-size:18px}}
section.ready {{background:#{ACTIVE}}}
</style>
<script defer src="/details-{index}.js"></script>
<main><h1>Путевой журнал</h1>
<section><h2>Озеро в горах</h2>
<p>К вечеру ветер стих. Внизу, за тёмными соснами, показались огни станции.</p></section>
<p>Вдоль берега до маяка и обратно через перевал.</p>
<a id="next" href="/wrong">Читать дальше</a></main>""".encode()


class Site(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        srv = self.server
        now = time.monotonic()
        if self.path == "/":
            index = len(srv.samples)
            srv.samples.append({"start": now})
            data, kind = article(index), "text/html; charset=utf-8"
        elif self.path.startswith("/details-") and self.path.endswith(".js"):
            index = int(self.path[9:-3])
            sample = srv.samples[index]
            assert "js" not in sample
            sample["js"] = now
            time.sleep(srv.delay)
            data = (b'document.querySelector("section").className="ready";'
                    b'document.querySelector("#next").href="/finished";')
            kind = "application/javascript"
            sample["sent"] = time.monotonic()
        elif self.path == "/finished":
            srv.finished.set()
            data, kind = b"<h1>OK</h1>", "text/html"
        else:
            srv.unexpected.append(self.path)
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)


def article_visible(rgb, width, height, paper):
    """Require a solid panel and white text inside it, excluding chrome."""
    color = bytes.fromhex(paper)
    marks = color * 24
    white = bytes.fromhex("ffffff")
    rows = ink = 0
    for y in range(height // 5, height * 3 // 4, 2):
        data = rgb[(y * width + width // 4) * 3:(y * width + width * 3 // 4) * 3]
        left, right = data.find(marks), data.rfind(marks)
        if left >= 0 and right - left >= 300:
            rows += 1
            ink += data[left:right].count(white)
    return rows >= 20 and ink >= 15


def exercise(qmp, server, args):
    def press(*keys):
        qmp.call("send-key", keys=[{"type": "qcode", "data": k} for k in keys],
                 **{"hold-time": 30})
        time.sleep(.095)

    def wait(marker):
        return ui["wait_for"](args.serial, 45, lambda log: marker in log, marker)

    wait("gui timings backend=gop")
    press("ctrl", "alt", "t")
    wait("desktop: builtin terminal opened window=")
    time.sleep(.6)
    for c in f"bg browser http://10.0.2.2:{server.server_port}/":
        press(*ui["KEYS"].get(c, ("shift", "semicolon") if c == ":" else (c,)))
    results = []
    dest = (args.output / "paint.ppm").resolve()
    for i in range(args.runs):
        key_time = time.monotonic()
        press("ret" if i == 0 else "f5")
        if i == 0:
            wait("desktop: workspace browser pid=")
        first = None
        while time.monotonic() - key_time < 35:
            if len(server.samples) <= i:
                time.sleep(.05)
                continue
            sample = server.samples[i]
            qmp.call("screendump", filename=str(dest))
            now = time.monotonic()
            w, h, rgb = ui["read_ppm"](dest)
            assert (w, h) == (1920, 1080)
            if first is None and article_visible(rgb, w, h, PAPER[i % len(PAPER)]):
                first = now
                if i == 0:
                    dest.replace(args.output / "article.ppm")
            if "sent" in sample and article_visible(rgb, w, h, ACTIVE):
                if first is None:
                    first = now
                break
            time.sleep(.06)
        else:
            raise TimeoutError(("first article or JS update missing", i, server.samples))
        row = {k: round((t - sample["start"]) * 1000, 1)
               for k, t in {"script_get_ms": sample["js"], "script_sent_ms": sample["sent"],
                            "article_ms": first, "complete_ms": now}.items()}
        row["key_to_get_ms"] = round((sample["start"] - key_time) * 1000, 1)
        row["before_script"] = first < sample["sent"]
        results.append(row)
        print(row, flush=True)
        (args.output / "paint.json").write_text(json.dumps(results, indent=2), encoding="utf-8")
        time.sleep(.3)
    press("tab")
    press("ret")
    assert server.finished.wait(15), ("script did not update link", server.unexpected)
    assert not server.unexpected and len(server.samples) == args.runs
    time.sleep(.4)
    press("ctrl", "w")
    log = wait("desktop job browser exit=0")
    assert log.count("UEFI entry reached") == 1 and "exit=139" not in log
    ui["media"]["parallel"]["helpers"]["check_panic"](log)
    if args.require_early:
        assert all(r["before_script"] for r in results), results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--delay", type=float, default=1.5)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--require-early", action="store_true")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    if not (1 <= args.runs <= 30 and 0 <= args.delay <= 15):
        parser.error("use 1–30 runs and a script delay of 0–15 seconds")
    args.output.mkdir(exist_ok=True, parents=True)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        server.delay = args.delay
        server.samples = []
        server.finished = threading.Event()
        server.unexpected = []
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
