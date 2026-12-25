#!/usr/bin/env python3
"""Exercise Web Crypto from the guest's own HTTP server without an Ethernet adapter.

The shared host/guest probe runs in JavaScript. The first button color
requires the full probe, the second requires a real click and a fresh UUID.
No keys, identifiers, or random byte strings are logged.
"""
from pathlib import Path
import runpy
import time

from gui_fixture import actions, arguments, enable_developer, gui, run, touch

web = runpy.run_path(str(Path(__file__).with_name("qemu-web.py")))


def exercise(qmp, out, root, reader):
    serial = root / "serial.log"
    key, command, capture, _ = actions(qmp, out, root, reader, "crypto")
    gui["wait_ready"](serial, "software", 120)
    gui["wait_for_gui_cycles"](serial, 2)
    log = serial.read_text(errors="replace")
    if "network inventory pci_nics=0" not in log or "TLS entropy from " not in log:
        raise RuntimeError("expected an offline guest with a seeded system generator")
    if "phone shell ready" in log:
        enable_developer(qmp, serial)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    for line in ("server start", "server publish /home/user/colors.html", "open browser"):
        command(line)
        gui["wait_for_gui_cycles"](serial, 3)
    key("ctrl", "l")
    gui["wait_for_gui_cycles"](serial, 1)
    command("http://localhost:8080/")

    def button(name, rgb):
        until = time.monotonic() + 90
        while True:
            # Reuse the same artifact while the script yields to the shell.
            screen = capture(name)
            try:
                web["require_area"](screen, rgb, 4200)
                return web["button_center"](screen, rgb, covered=True)
            except RuntimeError:
                if time.monotonic() >= until:
                    raise
                gui["wait_for_gui_cycles"](serial, 3)

    touch(qmp, *button("ready", (48, 90, 145)))
    button("changed", (18, 116, 92))
    log = serial.read_text(errors="replace")
    if log.count("UEFI entry reached") != 1 or "PANIC" in log:
        raise RuntimeError("browser guest failed or restarted")
    print("BROWSER_WEB_CRYPTO_PASS local HTTP, integer arrays, quotas, UUID and click")


if __name__ == "__main__":
    run(arguments(__doc__).parse_args(), exercise, seed="seed-web-crypto")
