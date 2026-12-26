#!/usr/bin/env python3
"""Run two fresh documents inside the packaged Orbita SDK Browser.

Pass the EFI and an image containing browser.orbpkg. Use
ORBITA_BROWSER_BOOTSTRAP=bytecode during packaging to require a compiled
runtime. The same test also supports the source-only build.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import threading

from gui_fixture import actions, arguments, gui, run

WEB = runpy.run_path(str(Path(__file__).with_name("qemu-web.py")))
PAGE = (Path(__file__).resolve().parent / "fixtures/web/sdk-runtime.html").read_bytes()


def exercise(qmp, out, root, server, reader):
    serial = root / "serial.log"
    key, command, capture, _ = actions(qmp, out, root, reader, "sdk")
    gui["wait_ready"](serial, "software", 140)
    gui["wait_for_gui_cycles"](serial, 1)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command(f"bg browser http://10.0.2.2:{server.server_port}/first")
    for page, length in (("first", 6), ("second", 7)):
        if page == "second":
            key("tab")
            gui["wait_for_gui_cycles"](serial, 1)
            key("ret")
        WEB["wait_for"](server, "/" + page, serial, timeout=160)
        try:
            WEB["wait_for"](server, f"/ready/{page}/{length}", serial, timeout=60)
        except TimeoutError:
            capture("stalled-" + page)
            key("ctrl", "shift", "j")
            gui["wait_for_gui_cycles"](serial, 3)
            capture("console-" + page)
            raise
        gui["wait_for_gui_cycles"](serial, 3)
        WEB["require_area"](capture(page), (19, 105, 92), 3500)
    if server.seen != ["/first", "/ready/first/6", "/second", "/ready/second/7"]:
        raise RuntimeError(f"unexpected requests {server.seen!r}")
    log = serial.read_text(errors="replace")
    if log.count("UEFI entry reached") != 1 or "desktop: workspace browser pid=" not in log:
        raise RuntimeError("expected one boot and a real SDK Browser workspace")
    print("BROWSER_SDK_RUNTIME_PASS independent documents, DOM, URL, TextEncoder and fetch")


def main():
    args = arguments(__doc__).parse_args()
    with ThreadingHTTPServer(("127.0.0.1", 0), WEB["Site"]) as server:
        WEB["prepare"](server, False)
        server.sources = {
            "/first": ("text/html; charset=utf-8", PAGE),
            "/second": ("text/html; charset=utf-8", PAGE),
            "/ready/first/6": ("text/plain", b"ok"),
            "/ready/second/7": ("text/plain", b"ok"),
        }
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            run(args, lambda qmp, out, root, reader: exercise(qmp, out, root, server, reader),
                network=True)
        finally:
            server.shutdown()
            worker.join(timeout=5)


if __name__ == "__main__":
    main()
