#!/usr/bin/env python3
"""Exercise real HTTPS origins in Orbita's browser. No fixture, seed or host HTTP client.

The default gate checks a public PyPI page, including the CSS, JS and images
received by the guest. It does NOT claim JavaScript ran just because it arrived.
Build the instrumented guest with --build, or supply its path via --efi.
"""
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import re
import runpy
import socket
import ssl
import subprocess
import tempfile
import time
from urllib.parse import urlsplit

from gui_fixture import actions, arguments, gui, move_pointer, run, touch
from web_actions import CRATES, complete, controls_visible, probe as action_probe
from web_timings import REPLY, summary
from web_origins import HOSTS, SCRIPT_GUEST, probe as origin_probe
from web_archive import PROJECT, verify as archive_probe
from web_playback import chart_frames, chart_transport, thumb, transport

PYPI = "https://pypi.org/project/requests/"
# Ten seconds of synthetic VP8 at 320x240, 30 fps, with no audio track.
CHART_HLS = ("https://cdn.jsdelivr.net/gh/nopass0/orbita@baa544c6bbef/"
             "crates/orbita-ui/src/apps/video/fixtures/hls/chart.m3u8")
WHITE_WEBM = "https://cdn.jsdelivr.net/gh/web-platform-tests/wpt@master/media/white.webm"
# Pin an inert download and its published digest (PyPI pip 25.3).
# A new disk is created for each run. The wheel is never installed.
WHEEL = ("https://files.pythonhosted.org/packages/44/3c/"
         "d717024885424591d5376220b5e836c2d5293ce2011523c9de23ff7bf068/"
         "pip-25.3-py3-none-any.whl")
WHEEL_SIZE = 1778622
WHEEL_SHA256 = "9655943313a94722b7774661c21049070f6bbb0a1516bf02f7c8d5d9201514cd"
PUBLIC = ("pypi-camo.freetls.fastly.net", "cdn.jsdelivr.net", "analytics.python.org",
          "donate.python.org", "media.ethicalads.io", "files.pythonhosted.org")


def domain(name):
    if (not name or len(name) > 253 or name.endswith((".localhost", ".local", ".test"))
            or "." not in name or not name.split(".")[-1].isalpha()
            or not all(re.fullmatch(r"(?!-)[a-z0-9-]{1,63}(?<!-)", label)
                       for label in name.split("."))):
        raise ValueError("a public DNS name is required")
    return name


def build(args, target, host):
    """Direct Internet by default. Optionally respect an explicit HTTP CONNECT proxy."""
    env = os.environ.copy()
    features = ["phone"] if args.phone else []
    if args.proxy:
        proxy = urlsplit(env.get("HTTPS_PROXY", ""))
        if (proxy.scheme != "http" or not proxy.hostname or proxy.username is not None
                or proxy.password is not None or proxy.path not in ("", "/")
                or proxy.query or proxy.fragment):
            raise ValueError("set HTTPS_PROXY to an unauthenticated HTTP CONNECT endpoint")
        address = ipaddress.IPv4Address(socket.gethostbyname(proxy.hostname))
        if address.is_loopback:
            address = ipaddress.IPv4Address("10.0.2.2")  # slirp's alias for the host loopback
        der = target / "proxy.der"
        der.write_bytes(ssl.PEM_cert_to_DER_cert(args.ca.read_text().strip()) if args.ca else b"")
        names = [host, *args.domain]
        if args.url == PYPI or args.archive:
            names.extend(PUBLIC)
        env.update(ORBITA_HTTPS_PROXY_ADDR=f"{address}:{proxy.port or 80}",
                   ORBITA_HTTPS_PROXY_HOSTS=",".join(map(domain, names)),
                   ORBITA_HTTPS_PROXY_DER=str(der.resolve()))
        features.append("web-online-proxy")
    else:
        features.append("web-online-trace")
    subprocess.run(["cargo", "kernel", "--locked", "--target-dir", str(target),
                    "--features", ",".join(features)], env=env, check=True)
    return target / "x86_64-orbita-uefi/release/orbita-kernel.efi"


def open_browser(qmp, out, root, verifier, phone):
    log = root / "serial.log"
    handset = None
    key, command, capture, _ = actions(qmp, out, root, verifier, "online")
    if phone:
        module = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
        handset = module["Phone"](qmp, out, root)
        handset.tap(78, 360)
        handset.settle(2)
        handset.move(24, 18)
        handset.frame("online-home")
    else:
        gui["wait_ready"](log, "software", 100)
        gui["wait_for_gui_cycles"](log, 1)
        key("ctrl", "alt", "t")
        gui["wait_for_gui_cycles"](log, 2)
        command("open browser")
        capture("home")
    key("ctrl", "l")
    gui["wait_for_gui_cycles"](log, 1)
    return key, handset


def context_probe(qmp, out, root, handset, key):
    """Exercise the link under the blue PyPI logo on a clean guest.
    Compare the popup area with the same page before and after Escape.
    A transient hover, a cursor or a whole-page navigation cannot pass.
    """
    before = gui["read_ppm"](out / "online-page.ppm")
    x, y = (37, 90) if handset else (544, 357)
    if before[:2] != ((480, 1040) if handset else (1920, 1080)):
        raise RuntimeError("unexpected dimensions for PyPI link test")
    serial = root / "serial.log"
    if handset:
        handset.move(x, y)
        handset.button(True)
        try:
            # The hold threshold is 480 ms of guest time. A slow TCG
            # frame can take longer than that while running JS.
            gui["wait_for_gui_cycles"](serial, 3)
            time.sleep(1.1)
        finally:
            handset.button(False)
    else:
        move_pointer(qmp, x, y)
        for down in (True, False):
            qmp.call("input-send-event", events=[
                dict(type="btn", data=dict(button="right", down=down))])
            gui["wait_for_gui_cycles"](serial, 1)

    def snap(name):
        gui["wait_for_gui_cycles"](serial, 3)
        time.sleep(.35)
        path = out / f"online-{name}.ppm"
        qmp.call("screendump", filename=str(path))
        return gui["read_ppm"](path)

    opened = snap("menu")
    key("esc")
    closed = snap("dismissed")
    def delta(frame):
        return sum(abs(before[2][i] - frame[2][i]) > 20
                   for row in range(y + 10, y + 186, 2)
                   for col in range(x + 12, x + 240, 2)
                   for i in [(row * before[0] + col) * 3 + 1])
    changed, remaining = delta(opened), delta(closed)
    if changed < 1300 or remaining * 3 > changed:
        raise RuntimeError(f"PyPI link menu not shown/dismissed ({changed}/{remaining})")
    print(f"BROWSER_ONLINE_LINK_MENU_PASS {changed}/{remaining}", flush=True)
    return dict(opened=changed, dismissed=remaining, gesture="hold" if handset else "right")


def visit(qmp, out, root, verifier, args, host):
    serial = root / "serial.log"
    key, handset = open_browser(qmp, out, root, verifier, args.phone)
    for c in args.url:
        key(*{".": ("dot",), "-": ("minus",), "/": ("slash",),
              ":": ("shift", "semicolon"), "_": ("shift", "minus"), "@": ("shift", "2")}.get(c, (c,)))
    start = time.monotonic()
    key("ret")
    events = []
    first_style = None
    scripts_stop = None
    page = PYPI if args.archive else args.url
    wait_controls = args.actions or args.archive or args.url == CRATES
    visible = None
    next_controls = 0
    download = None
    chart = None
    playback = None
    clip = 'HLS' if args.hls else 'WebM'
    next_paint = .3
    previous = 0
    shots = iter([1, 4, 10, 20, 40, 80, 120])
    next_shot = next(shots)
    while True:
        elapsed = time.monotonic() - start
        log = serial.read_text(errors="replace")
        if "PANIC:" in log or "Exception Type" in log:
            raise RuntimeError("guest stopped during navigation")
        if log.count("UEFI entry reached") != 1:
            raise RuntimeError("guest restarted during navigation")
        lines = [line for line in log.splitlines() if "web-online: " in line]
        if len(lines) > previous:
            for line in lines[previous:]:
                print(f"{elapsed:.2f}s {line}", flush=True)
                events.append([round(elapsed, 3), line])
            previous = len(lines)
        if args.download and download is None and any(
                name == host and int(status) == 200 and int(size) == WHEEL_SIZE
                for _, status, size, name, _ in REPLY.findall(log)):
            # Network completion is logged inside the same update that
            # installs the response. The key is consumed on the next frame.
            # The periodic five-second GUI statistics are not a paint fence.
            before = time.monotonic()
            key("ctrl", "s")
            _, _, _, persisted = actions(qmp, out, root, verifier, "saved")
            content = persisted("Загрузки/pip-25.3-py3-none-any.whl")
            checked = time.monotonic()
            digest = hashlib.sha256(content).hexdigest()
            if digest != WHEEL_SHA256 or len(content) != WHEEL_SIZE:
                raise RuntimeError("persisted content differs from PyPI's published digest")
            download = dict(bytes=len(content), sha256=digest,
                            save_verified_by_s=round(checked - before, 3),
                            total_verified_by_s=round(checked - start, 3))
            print("BROWSER_ONLINE_SAVED_PASS", download, flush=True)
            # Give the post-save notice one presentation without charging
            # screenshot latency to the disk or network measurements.
            time.sleep(0.35)
            qmp.call("screendump", filename=str(out / "online-saved.ppm"))
            if handset:
                handset.tap(240, 575)
            else:
                touch(qmp, 931, 668)
            gui["wait_for_gui_cycles"](serial, 2)
            qmp.call("screendump", filename=str(out / "online-folder.ppm"))
            break
        if (args.webm or args.hls) and elapsed >= next_paint:
            probe = out / "online-probe.ppm"
            qmp.call("screendump", filename=str(probe))
            frame = gui["read_ppm"](probe)
            if args.hls:
                # The six bars are present in the initial picture only.
                chart = chart or chart_transport(frame)
            controls = chart if args.hls else transport(frame)
            pos = thumb(frame, controls) if controls else None
            observed = round(time.monotonic() - start, 3)
            if pos is not None:
                left, right, bar = controls
                if playback is None:
                    playback = dict(visible_by_s=observed, positions=[[observed, pos]],
                                    bar_width=right - left, advanced=False)
                    probe.replace(out / "online-first.ppm")
                    print(f"{clip} controls and picture visible by {observed}s", flush=True)
                    playback["click_at_s"] = round(time.monotonic() - start, 3)
                    if handset:
                        handset.tap(left + 28, bar)
                    else:
                        touch(qmp, left + 28, bar)
                elif pos > playback["positions"][-1][1]:
                    playback["positions"].append([observed, pos])
                    if len(playback["positions"]) == 2:
                        playback["motion_by_s"] = observed
                    if pos - playback["positions"][0][1] >= (right - left) * .18:
                        if not playback["advanced"]:
                            probe.replace(out / "online-playing.ppm")
                        playback["advanced"] = True
                    if len(playback["positions"]) <= 15:
                        print(f"{clip} transport at {observed}s x={pos}", flush=True)
            next_paint = observed + (.15 if args.hls else .35 if args.phone else .55)
        if page == PYPI and first_style is None and elapsed >= next_paint:
            # Classify only a large patch of PyPI's real project masthead,
            # not the browser's own loading indicator. Bound disk overhead
            # to a single overwritten screenshot while waiting for paint.
            probe = out / "online-probe.ppm"
            qmp.call("screendump", filename=str(probe))
            _, _, pixels = gui["read_ppm"](probe)
            if pixels.count(bytes([0, 109, 173])) >= 6000:
                first_style = round(time.monotonic() - start, 3)
                probe.replace(out / "online-first-style.ppm")
                print(f"PyPI masthead visible by {first_style}s", flush=True)
            next_paint = time.monotonic() - start + (.5 if args.phone else .85)
        if elapsed >= next_shot:
            qmp.call("screendump", filename=str(out / f"online-{next_shot:03d}.ppm"))
            next_shot = next(shots, float("inf"))
        if args.scripts and scripts_stop is None and "web-online: scripts " in log:
            # Allow the published tree to be styled and painted.
            scripts_stop = elapsed + 7
        if (wait_controls and visible is None and elapsed >= next_controls
                and (scripts_stop is not None or not args.scripts)):
            probe = out / "online-controls-probe.ppm"
            qmp.call("screendump", filename=str(probe))
            if controls_visible(page, gui["read_ppm"](probe)):
                visible = round(time.monotonic() - start, 3)
                probe.replace(out / "online-controls.ppm")
                print(f"Page controls visible by {visible}s", flush=True)
            next_controls = time.monotonic() - start + (.65 if args.phone else 1.0)
        if complete(elapsed, args.seconds, scripts_stop, wait_controls, visible):
            break
        time.sleep(.2)
    final = out / "online-page.ppm"
    qmp.call("screendump", filename=str(final))
    if wait_controls:
        ready = controls_visible(page, gui["read_ppm"](final))
        if ready and visible is None:
            visible = round(time.monotonic() - start, 3)
    replies = [(int(ticket), int(status), int(size), name, mime)
               for ticket, status, size, name, mime in REPLY.findall(log)]
    if args.hls and playback and playback["advanced"]:
        playback["frames"] = chart_frames(out)
        print("HLS chart", playback["frames"], flush=True)
    report = summary(log)
    report.update(host=host, phone=args.phone, events=events, responses=replies, download=download, playback=playback,
                  masthead_visible_by_s=first_style, controls_visible_by_s=visible,
                  observed_s=round(time.monotonic() - start, 3))
    if args.context and first_style is not None:
        report["context"] = context_probe(qmp, out, root, handset, key)
    (out / "network.json").write_text(json.dumps(
        report,
        ensure_ascii=False, indent=2), encoding="utf-8")
    ok = [(name, mime) for _, status, size, name, mime in replies if 200 <= status < 300 and size]
    if args.download:
        if download is None:
            raise RuntimeError("pinned download did not finish")
    elif args.webm or args.hls:
        if args.hls:
            expected = [(223, "application/vnd.apple.mpegurl"), (1372, "video/mp4"),
                        (11165, "video/iso.segment"), (15996, "video/iso.segment")]
            if [(size, mime) for _, status, size, name, mime in replies
                    if name == host and status == 200] != expected or len(replies) != len(expected):
                raise RuntimeError("incomplete HLS chart, expected playlist, init and both segments")
        elif (host, "video/webm") not in ok:
            raise RuntimeError("no WebM from the selected public origin")
        print(f"BROWSER_ONLINE_{clip.upper()}_RECEIVED", flush=True)
        if playback is None or not playback["advanced"] or len(playback["positions"]) < 3:
            raise RuntimeError("no advancing native timeline on the video surface")
        print(f"BROWSER_ONLINE_{clip.upper()}_TIMELINE_PASS", flush=True)
        if report["videos"]:
            print("Playback sample", report["videos"][-1], flush=True)
        if args.frames:
            # Only frames 1, 2 and every tenth submission enter the log.
            # On a 12-frame clip also compare framebuffer pixels above:
            # CPU contention can skip intermediates, including the tenth.
            if args.hls:
                advanced = playback.get("frames") and any(
                    v["samples"] >= 2 and v["submitted"] >= 2 and v["pts_us"] > 0
                    for v in report["videos"])
            else:
                advanced = any(v.get("sample_fps", 0) > 0 and v["pts_us"] >= 2_000_000
                               and v["submitted"] >= 10 for v in report["videos"])
            if not advanced:
                raise RuntimeError("video timestamps did not advance over several submissions")
            print(f"BROWSER_ONLINE_{clip.upper()}_FRAMES_PASS", flush=True)
    elif (host, "text/html") not in ok:
        raise RuntimeError(f"no successful HTML from {host}, inspect the guest screen and log")
    else:
        print(f"BROWSER_ONLINE_HTML_PASS {host}", flush=True)
    if args.scripts:
        if not report["scripts"]:
            raise RuntimeError("no initial script publication in guest before deadline")
        entry = report["scripts"][0]
        print("Initial JS", entry, flush=True)
        if entry["status"] != "published" or entry["errors"]:
            raise RuntimeError("initial script run failed or reported an error")
        print("BROWSER_ONLINE_SCRIPT_PASS", flush=True)
    if wait_controls and not ready:
        raise RuntimeError(f"page controls not visible on {host} within {args.seconds}s")
    if args.actions or args.archive:
        def snap(path):
            qmp.call("screendump", filename=str(path))
            return gui["read_ppm"](path)

        def tap(x, y):
            if handset:
                handset.tap(x, y)
            else:
                touch(qmp, x, y)
            gui["wait_for_gui_cycles"](serial, 1)

        def archive():
            # Capture the first network frames without waiting for the slow
            # periodic GUI statistics after pointer-up.
            _, _, _, persisted = actions(qmp, out, root, verifier, "archive")

            def click(x, y):
                if handset:
                    handset.move(x, y)
                    handset.button(True)
                else:
                    move_pointer(qmp, x, y)
                    qmp.call("input-send-event", events=[
                        dict(type="btn", data=dict(button="left", down=True))])
                    time.sleep(.18)
                qmp.call("input-send-event", events=[
                    dict(type="btn", data=dict(button="left", down=False))])

            def scroll():
                if handset:
                    handset.swipe(408, 798, 408, 419)
                else:
                    move_pointer(qmp, 1234, 770)
                    for _ in range(8):
                        qmp.call("input-send-event", events=[
                            dict(type="btn", data=dict(button="wheel-down", down=down))
                            for down in (True, False)])
                        time.sleep(.12)
            def pointer_out():
                move_pointer(qmp, 1430, 690)

            return archive_probe(out, snap, click, scroll, persisted, serial,
                                 pointer_out=None if handset else pointer_out, key=key)

        report["interaction"] = action_probe(page, out, snap, tap, key,
                                             archive=archive if args.archive else None)
        if args.archive:
            action_log = serial.read_text(errors="replace")
            report.update(summary(action_log))
            report["responses"] = [(int(ticket), int(status), int(size), name, mime)
                                   for ticket, status, size, name, mime in REPLY.findall(action_log)]
            report["observed_s"] = round(time.monotonic() - start, 3)
        (out / "network.json").write_text(json.dumps(
            report, ensure_ascii=False, indent=2), encoding="utf-8")
        print("BROWSER_ONLINE_ACTIONS_PASS", report["interaction"], flush=True)
    for ticket, item in report["requests"].items():
        if "effective_mbit_s" in item:
            print(f"#{ticket} {item['mime']} {item['transfer_bytes']} B "
                  f"in {item['end_to_end_ms']} ms ({item['effective_mbit_s']} Mbit/s)", flush=True)
    print("Concurrent requests", report["in_flight"], flush=True)
    print("Concurrent bodies", report["receiving_body"], flush=True)
    print(f"Received {report['success']} / {report['observed']}, failures {report['failed']}",
          flush=True)
    if args.url == PYPI or args.archive:
        _, _, data = gui["read_ppm"](final)
        missing = [kind for kind in ("text/css", "javascript", "image/")
                   if not any(kind in mime for _, mime in ok)]
        if data.count(bytes([0, 109, 173])) < 6000:
            missing.append("rendered PyPI masthead")
        if missing:
            raise RuntimeError("missing " + ", ".join(missing))
        if args.context and "context" not in report:
            raise RuntimeError("PyPI header did not become available for the context menu")
        print("BROWSER_ONLINE_PYPI_RESOURCES_PASS", flush=True)


def main():
    p = arguments(__doc__)
    p.add_argument("--phone", action="store_true")
    p.add_argument("--build", action="store_true", help="build a disposable instrumented guest")
    p.add_argument("--proxy", action="store_true", help="build with the HTTPS_PROXY endpoint")
    p.add_argument("--ca", type=Path, help="additional PEM issuer only for this temporary proxy guest")
    p.add_argument("--domain", action="append", default=[], help="additional public proxy destination")
    p.add_argument("--seconds", type=int, default=90)
    p.add_argument("--settle-seconds", type=int, default=0,
                   help="additional host seconds to observe an origin's initial JS result (0-150)")
    p.add_argument("--observe-after", type=int, default=0,
                   help="observe an origin for this many host seconds after JS publication (0-150)")
    p.add_argument("--context", action="store_true",
                   help="open and dismiss the PyPI link menu with a right click or a phone hold")
    p.add_argument("--actions", action="store_true",
                   help="require a tab switch on PyPI or editing the search field on crates.io")
    p.add_argument("--scripts", action="store_true",
                   help="require error-free initial JS publication (public origins need --settle-seconds)")
    p.add_argument("--frames", action="store_true",
                   help="with --webm or --hls, require advancing decoder timestamps in the guest")
    p.add_argument("--check-playback", choices=("request", "frames"),
                   help="observe a Play request or try the native Play shortcut once and require motion")
    p.add_argument("--watch-button", action="store_true",
                   help="on a recorded cold YouTube watch page, press only the recognized play control")
    p.add_argument("--record-navigation", action="store_true",
                   help="save a silent MP4 of one fixed desktop site (requires ffmpeg)")
    p.add_argument("--origin-site", choices=("both", "youtube", "twitch"), default="both",
                   help="open a single public site on a fresh guest, or both in one tab")
    target = p.add_mutually_exclusive_group()
    target.add_argument("--watch-pages", action="store_true",
                        help="measure a fixed YouTube watch page and NASA Twitch channel")
    target.add_argument("--origins", action="store_true",
                        help="measure YouTube and Twitch home page responses, no playback")
    target.add_argument("--url", default=PYPI)
    target.add_argument("--archive", action="store_true",
                        help="click the pinned Requests source archive on PyPI and verify the saved file")
    target.add_argument("--hls", action="store_true", help="play the pinned two-segment HLS chart")
    target.add_argument("--webm", action="store_true", help="load the silent WPT VP8 test video")
    target.add_argument("--download", action="store_true",
                        help="download a pinned PyPI wheel and verify its digest on the guest disk")
    args = p.parse_args()
    # Allow observing the guest's 120 s cold-start watchdog under TCG.
    # This host-side observation window never extends the worker's deadline.
    if not 0 <= args.settle_seconds <= 150:
        p.error("--settle-seconds must be between 0 and 150")
    if args.settle_seconds and not (args.origins or args.watch_pages):
        p.error("--settle-seconds requires --origins or --watch-pages")
    if not 0 <= args.observe_after <= 150:
        p.error("--observe-after must be between 0 and 150")
    if args.observe_after and not args.settle_seconds:
        p.error("--observe-after requires a positive --settle-seconds")
    if args.check_playback and not (args.watch_pages and args.scripts and args.observe_after):
        p.error("--check-playback requires --watch-pages, --scripts and a positive --observe-after")
    if args.check_playback == "frames" and (
            args.phone or args.proxy or args.ca or args.observe_after < 10):
        p.error("frame checks require a direct desktop guest and at least 10 s of observation")
    if args.watch_button and not (
            args.record_navigation and args.origin_site == "youtube"
            and args.check_playback == "frames" and args.observe_after >= 20):
        p.error("--watch-button needs a single recorded YouTube frame check and at least 20 seconds")
    if args.record_navigation:
        from web_recording import validate
        try:
            validate(args)
        except ValueError as error:
            p.error(str(error))
    if args.origin_site != "both" and not (args.origins or args.watch_pages):
        p.error("--origin-site requires --origins or --watch-pages")
    if args.origins or args.watch_pages:
        if args.actions or args.context or args.frames or args.domain:
            p.error("public page probes allow only their built-in hosts and bounded checks")
        if args.scripts and not args.settle_seconds:
            p.error("--scripts on public origins requires a positive --settle-seconds")
        args.url = f"https://{HOSTS[0]}/"
        if args.proxy:
            args.domain = list(HOSTS[1:])
    if args.archive:
        if args.context or args.actions:
            p.error("--archive requires its own page interaction")
        if not args.verifier.is_file():
            p.error("build gui_workflow_disk before testing --archive")
        args.url = PROJECT
        args.scripts = True
    if args.actions:
        if args.context or args.webm or args.hls or args.download or args.url not in (CRATES, PYPI):
            p.error("--actions requires only the default PyPI page or --url https://crates.io/")
        args.scripts = True
    if args.context and (args.webm or args.hls or args.download or args.url != PYPI):
        p.error("--context requires the default PyPI page")
    if args.frames and not (args.hls or args.webm):
        p.error("--frames requires --webm or --hls")
    if args.scripts and (args.webm or args.hls or args.download):
        p.error("--scripts requires an HTML page")
    if args.webm:
        args.url = WHITE_WEBM
    if args.hls:
        args.url = CHART_HLS
    if args.download:
        args.url = WHEEL
        if not args.verifier.is_file():
            p.error("build gui_workflow_disk before testing --download")
    if (args.proxy and not args.build) or ((args.ca or args.domain) and not args.proxy):
        p.error("--proxy requires --build and --ca/--domain require --proxy")
    if not re.fullmatch(r"https://[a-z0-9.-]+(?:/[a-z0-9./_@-]*)?", args.url) or len(args.url) > 150:
        p.error("use a short, lowercase public HTTPS URL without credentials or query")
    host = domain(urlsplit(args.url).hostname)
    if not 1 <= args.seconds <= 600:
        p.error("choose 1..600 seconds")
    with tempfile.TemporaryDirectory(prefix="orbita-online-") as work:
        if args.build:
            args.efi = build(args, Path(work), host)
        # Match the ordinary V8 browser fixture, including the memory needed
        # for a private process while the compositor and packages are resident.
        origins = args.origins or args.watch_pages
        guest = SCRIPT_GUEST if origins or args.scripts else {}
        if origins:
            def navigate(qmp, out, root, verifier):
                if not args.record_navigation:
                    return origin_probe(qmp, out, root, verifier, args, open_browser)
                from web_recording import recording
                gui["wait_ready"](root / "serial.log", "software", 100)
                with recording(qmp, out, gui["read_ppm"]) as display:
                    return origin_probe(display, out, root, verifier, args, open_browser)

            run(args, navigate, network=True, portrait=args.phone, **guest)
        else:
            run(args, lambda *params: visit(*params, args, host), network=True, portrait=args.phone, **guest)


if __name__ == "__main__":
    main()
