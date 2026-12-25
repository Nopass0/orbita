#!/usr/bin/env python3
"""Opt-in live web smoke. Only Orbita resolves names, opens TLS and fetches sites."""
import argparse
from pathlib import Path
import re
import runpy
import subprocess
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))
SITES = {
    "example": "https://example.org/",
    "example-http": "http://example.org/",
    "google": "https://www.google.com/",
    "google-search": "https://www.google.com/search?q=orbita",
    "search": "https://html.duckduckgo.com/html/?q=orbita",
    "youtube": "https://www.youtube.com/",
    "mdn": "https://developer.mozilla.org/",
}
KEYS = {**ui["KEYS"], "-": ("minus",), ":": ("shift", "semicolon"),
        "?": ("shift", "slash")}


def has_content(path):
    """Exclude Orbita's toolbar, progress bar, scrollbar and resting cursor.

    This only schedules the screenshot. Pixel changes do not prove site
    compatibility. The HTTP assertion above the capture is independent.
    """
    w, h, pixels = ui["read_ppm"](path)
    if (w, h) != (1920, 1080):
        raise AssertionError("web capture requires a 1920x1080 GOP desktop")
    hits = 0
    for row in range(210, 878, 2):
        line = pixels[(row*w + 363)*3:(row*w + 1488)*3]
        if 530 <= row <= 590:
            line = line[:(932-363)*3] + line[(1000-363)*3:]
        gray = line[1::6]
        if max(gray) - min(gray) >= 26:
            hits += 1
            if hits >= 5:
                return True
    return False


def capture_page(qmp, serial, path):
    # A fixed pause often captured only a white first paint on cold TLS.
    started = time.monotonic()
    while time.monotonic() - started < 36:
        time.sleep(1)
        ui["media"]["parallel"]["helpers"]["check_panic"](ui["read_serial"](serial))
        qmp.call("screendump", filename=str(path))
        if has_content(path):
            # Let lazy visible image requests and their repaint finish.
            time.sleep(3)
            qmp.call("screendump", filename=str(path))
            print(path.stem, "visible content, inspect screenshot", flush=True)
            return
    print(path.stem, "no visible content detected, inspect screenshot", flush=True)


def exercise(qmp, serial, out, sites, capture, summary):
    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.14)

    def wait(marker, offset=0, timeout=60):
        log = ui["wait_for"](serial, timeout, lambda s: marker in s[offset:], marker)
        assert log.count("UEFI entry reached") == 1
        ui["media"]["parallel"]["helpers"]["check_panic"](log)
        assert "exit=139" not in log
        return log[offset:]

    def command(text):
        offset = len(ui["read_serial"](serial))
        for char in text:
            keys(*KEYS.get(char, (char,)))
        keys("ret")
        return offset

    wait("gui timings backend=gop")
    keys("ctrl", "alt", "t")
    wait("desktop: builtin terminal opened window=")
    time.sleep(1)
    failures = []
    for site in sites:
        url = SITES[site]
        # Filter before pagination. Pages with more than 40 header rows
        # otherwise put their original document on a later network page.
        probe = ("summary " + url) if summary else ("network " + url + " 1 document")
        mark = command("bg browser --devtools " + probe)
        log = wait("desktop job browser exit=", mark, 150)
        statuses = re.findall(r"GET\s+(\d{3})\s+\d+ ms\s+\d+ B\s+document", log)
        ok = "desktop job browser exit=0" in log and "200" in statuses
        print(site, "document status", statuses, "pass" if ok else "check serial", flush=True)
        if summary:
            processed = re.findall(r"info\s+Processed (\d+) page scripts", log)
            print(site, "script count", processed or "see guest console", flush=True)
        if not ok:
            failures.append(site)
        if capture:
            time.sleep(1)
            mark = command("bg browser " + url)
            wait("desktop: workspace browser pid=", mark)
            capture_page(qmp, serial, (out / (site + ".ppm")).resolve())
            keys("ctrl", "w")
            wait("desktop job browser exit=0", mark, 150)
        time.sleep(1)
    assert not failures, ("Web document did not complete with 200", failures)
    print("HTTP status only. This does not verify login, media playback or complete rendering.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--site", choices=tuple(SITES), action="append")
    parser.add_argument("--capture", action="store_true", help="open each site again for manual inspection")
    parser.add_argument("--summary", action="store_true", help="include console with abbreviated network report")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        try:
            exercise(ui["Qmp"](proc.stdout, proc.stdin), args.serial, args.output,
                     args.site or ["example"], args.capture, args.summary)
        finally:
            proc.terminate()


if __name__ == "__main__":
    main()
