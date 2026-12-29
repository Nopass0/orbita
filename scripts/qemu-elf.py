#!/usr/bin/env python3
"""Boot one ELF probe or an offline --profile-fixture in a disposable VM."""
import argparse
import contextlib
import re
import socketserver
import threading
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import time

helper = runpy.run_path(str(Path(__file__).with_name("qemu-native-app.py")))
create_orbitafs = runpy.run_path(str(Path(__file__).with_name("orbita_disk.py")))["create"]
graphics = runpy.run_path(str(Path(__file__).with_name("elf_graphics.py")))
chromium = runpy.run_path(str(Path(__file__).with_name("elf_chromium.py")))
SERVO_PAGES = ("servo-page", "servo-http")
SERVO_SESSIONS = ("servo-live", "servo-navigation", "servo-https", "servo-webm")
CHROME_PROFILES = ("chromium", "chrome")
CHROME_FRAMES = {f"{name}-{kind}": name
                 for name in CHROME_PROFILES for kind in ("frame", "http")}
# Pinned 7.5.4 ELF closure. The dynamic loader itself is checked by
# command path. A missing library must not pass as an application launch.
TELEGRAM_LIBRARIES = frozenset("""
    libX11.so.6 libXau.so.6 libXdmcp.so.6 libXext.so.6 libXrender.so.1 libatomic.so.1
    libblkid.so.1 libbrotlicommon.so.1 libbrotlidec.so.1 libbz2.so.1.0 libc.so.6
    libcairo.so.2 libdatrie.so.1 libdl.so.2 libexpat.so.1 libffi.so.8 libfontconfig.so.1
    libfreetype.so.6 libfribidi.so.0 libgio-2.0.so.0 libglib-2.0.so.0 libgmodule-2.0.so.0
    libgobject-2.0.so.0 libgraphite2.so.3 libharfbuzz.so.0 libm.so.6 libmount.so.1
    libpango-1.0.so.0 libpangocairo-1.0.so.0 libpangoft2-1.0.so.0 libpcre2-8.so.0
    libpixman-1.so.0 libpng16.so.16 libpthread.so.0 librt.so.1 libselinux.so.1
    libthai.so.0 libxcb-render.so.0 libxcb-shm.so.0 libxcb.so.1 libz.so.1
""".split())
TELEGRAM_PROBES = ("telegram-link", "telegram-quit", "telegram-window")

v8 = runpy.run_path(str(Path(__file__).with_name("elf_v8.py")))

REQUIRED = {
    "v8": v8["REQUIRED"],
    "v8-dom": v8["REQUIRED"],
    **{f"{name}-dom": ["<output>42</output>", '<body class="live">', 'class="moon"',
                       f"[app] elf: @{name}-dom exit=0"] for name in CHROME_PROFILES},
    **{suite: [f"[app] elf: {name} PNG ", f"[app] elf: @{suite} exit=0"]
       for suite, name in CHROME_FRAMES.items()},
    **{suite: ["[app] elf: @profile exit=0", "[app] Orbita Servo JS 42",
               "[app] elf: @servo-page exit=0"] for suite in SERVO_PAGES},
    "servo-live": ["[app] elf: @profile exit=0", "[app] Orbita Servo JS 42",
                   "[app] elf: WebDriver GET /status status=200",
                   "[app] elf: WebDriver POST /session status=200",
                   "[app] elf: Servo click updated title Orbita 42",
                   "[app] elf: @servo-live exit=0"],
    "servo-navigation": ["[app] elf: @profile exit=0", "[app] Orbita Servo JS 42",
                         "[app] elf: WebDriver POST /session status=200",
                         "[app] elf: Servo navigation 1 ready http://10.0.2.2:18165/servo.html",
                         "[app] elf: Servo navigation 2 ready http://10.0.2.2:18165/next.html",
                         "[app] elf: Servo navigation 3 ready http://10.0.2.2:18165/servo.html",
                         "[app] elf: @servo-navigation exit=0"],
    "servo-https": ["[app] elf: @profile exit=0", "[app] elf: WebDriver POST /session status=200",
                    "[app] elf: Servo navigation 1 ready https://example.com/",
                    "[app] elf: @servo-https exit=0"],
    "probe": ["elf: probe only"],
    "servo-media": ["[app] elf: @profile exit=0", "[app] elf: /servo/servoshell exit=0"],
    "servo-webm": ["[app] elf: @profile exit=0", "[app] elf: WebDriver POST /session status=200",
                   "[app] elf: Servo WebM two frames 160x90 ", "[app] elf: @servo-media exit=0"],
    "base": ["[app] Orbita build shell ready", "[app] JS sum 5050", "[app] TCC guest result 42",
             "[app] signal result 42", "[app] local IPC result 42", "[app] fd transfer verified",
             "[app] elf: /tmp/a exit=0"],
    "node": ["[app] V8 ", "[app] sync abc", "[app] promise 42", "[app] timer ok", "[app] async abc"],
    "process": ["[app] fork exec wait pipe result 42", "[app] long argv verified",
                "[app] shell child 42"],
    "memory": ["[app] mprotect transitions 2500 elapsed_us ",
               "[app] mprotect boundary and hole verified", "[app] shared mmap aliases and fork verified",
               "[app] shared mmap writeback verified", "[app] fallocate reserve and zero extension verified",
               "[app] shared mmap remap after exec verified", "[app] memfd shared bytes and seals verified",
               "[app] elf: @offline exit=0"],
    "process-pidfd": ["[app] elf: @profile exit=0",
                      "[app] elf: starting @offline\t/home/pidfd",
                      "[app] pidfd exit 37 observed twice and reaped once",
                      "[app] elf: @offline exit=0"],
    "process-local": ["[app] truncate and zero regrowth ok", "[app] Unix listener accepted child 42",
                      "[app] SIGCHLD and waitpid status 7", "[app] no_new_privs inherited",
                      "[app] PI futex ownership transferred",
                      "[app] elf: @offline exit=0"],
    "compiler": ["[app] Rebuilt compiler result 42", "[app] elf: @build-tcc exit=0"],
    "compiler-offline": ["[app] Rebuilt compiler result 42", "[app] elf: @build-tcc exit=0",
                         "[app] elf: TinyCC upstream tests2 passed 9", "[app] elf: @test-tcc exit=0",
                         "[app] IP disabled and local socket pair ready", "[app] elf: @offline exit=0"],
    "tcp": ["[app] tcp round trip reply 42"],
    "tcp-parallel": ["[app] parallel TCP verified 16384", "[app] elf: /usr/bin/node exit=0"],
    "bun": ["[app] Bun ", "[app] elf: /package/bin/bun exit=0"],
    "bootstrap": ["[app] Rebuilt compiler result 42", "[app] elf: built /home/.ports/tcc-built",
                  "[app] tcc version 0.9.28rc-orbita-"],
    "node-online": ["[app] elf: node ready", "[app] Orbita V8 "],
    "gcc": ["[app] C from source 42", "[app] C++17 from source 42", "[app] Make recipe complete",
            "[app] elf: /tmp/cxx-proof exit=0", "[app] elf: /usr/bin/ninja exit=0"],
    "python3": ["[app] Python script 42", "[app] elf: /usr/bin/python3 exit=0"],
    "rustc": ["[app] Rust from source 42", "[app] elf: /tmp/rust-proof exit=0",
              "[app] elf: /usr/bin/cargo exit=0"],
    "sdk-native": ["[app] elf: @profile exit=0",
                   "[app] native-sdk: proof-c exit=42", "[app] native-sdk: proof-cxx exit=42",
                   "[app] native-sdk: proof-rs exit=42", "[app] elf: @sdk-native exit=0"],
    "zed-snippet": ["[app] elf: @profile exit=0", "test_snippet_with_nested_placeholders ... ok",
                    "[app] elf: zed-source snippet 9 upstream tests passed", "[app] elf: @component exit=0"],
    "bun-schedule": ["[app] elf: @profile exit=0", "every_file_ends_once_whatever_the_order_of_events ... ok",
                     "[app] elf: bun-source test_schedule 11 upstream tests passed", "[app] elf: @component exit=0"],
    "servo-xpath": ["[app] elf: @profile exit=0", "parse_variable_reference ... ok",
                    "[app] elf: servo-source xpath 11 upstream tests passed", "[app] elf: @component exit=0"],
    "node-base": ["[app] elf: @profile exit=0", "configure completed successfully",
                  "AR obj/deps/histogram/libhistogram.a", "AR obj/deps/llhttp/libllhttp.a",
                  "AR obj/deps/llhttp/libllhttp_sse42.a",
                  "AR obj/tools/v8_gypfiles/libv8_libbase.a", "[app] elf: Ninja archives up to date",
                  "[app] elf: verified V8 base SSE2, llhttp GET, histogram 42",
                  "[app] elf: @node-base exit=0"],
    "node-build": ["[app] elf: @profile exit=0", "configure completed successfully",
                   "[app] elf: verified Node 22.24.0 with V8 42", "[app] elf: @node-build exit=0"],
    "node-configure": ["[app] elf: @profile exit=0", "configure completed successfully",
                       "[app] node:", "[app] elf: @offline exit=0"],
    "cargo": ["[app] script interpreter first", "[app] script interpreter second",
              "[app] Cargo build script and path dependency 42", "[app] elf: @offline exit=0"],
    "zed-spec": ["[app] elf: @profile exit=0", "[app] Zed System Specs (from CLI):",
                 "[app] Zed: v1.33.0", "[app] Architecture: x86_64", "[app] elf: @offline exit=0"],
    "zed": ["[app] Zed 1.33.0", "[app] elf: /zed.app/bin/zed exit=0", "Usage: zed-editor",
            "[app] elf: /zed.app/libexec/zed-editor exit=0"],
    "dash": ["[app] elf: @profile exit=0", "[app] dash sum 42", "[app] elf: @offline exit=0"],
    "steam-installer": ["[app] elf: @profile exit=0", "[app] /usr/games/steam: 120: yad: not found",
                        "[app] steam: Installation cancelled",
                        "[app] launcher exit=1", "[app] links ready in /home/.steam/debian-installation",
                        "[app] elf: @offline exit=0"],
    "telegram-link": ["[app] elf: @profile exit=0",
                      "[app] elf: starting @offline\t/lib64/ld-linux-x86-64.so.2\t--list\t/Telegram/Telegram",
                      "[app] elf: @offline exit=0"],
    "gdbus-desktop": ["desktop: load elf pid=", "desktop: native window opened elf pid=",
                      "[app] elf: gdbus ready", "[app] elf: gdbus exit=0 notifications=1"],
    "telegram-desktop": ["desktop: load elf pid=", "desktop: native window opened elf pid=",
                         "[app] elf: Wayland view presented ",
                         "[app] elf: Wayland view updated after pointer input"],
    "telegram-window": ["[app] elf: @profile exit=0",
                        "[app] elf: starting @telegram-frame",
                        "[app] elf: @telegram-frame exit=0"],
    "telegram-quit": ["[app] elf: @profile exit=0",
                      "[app] elf: starting @offline\t/Telegram/Telegram\t-quit",
                      "[app] elf: @offline exit=0"],
    "chrome": ["[app] elf: @profile exit=0",
               "[app] elf: starting @offline\t/opt/google/chrome/chrome\t--version",
               "[app] Google Chrome 159.0.8154.112", "[app] elf: @offline exit=0"],
    "chromium": ["[app] Chromium 142.0.7444.59", "[app] elf: /usr/lib/chromium/chromium exit=0"],
    "servo": ["[app] Version: Servo 0.9.0", "[app] elf: /servo/servoshell exit=0"],
    "bun-online": ["[app] elf: bun ready", "[app] Orbita Bun "],
    "online": ["[app] elf: qjs ready", "[app] Orbita network port 42"],
}


REQUIRED["memory-pie"] = [
    *REQUIRED["memory"], "[app] private image fork isolation verified",
    "[app] private image exec isolation verified", "[app] ELF per-thread scheduling queries verified",
]


def has_panic(log):
    """Trace lines can include libpanic_unwind while rustc is still compiling."""
    if "panic" not in log.lower():
        return False
    for line in log.splitlines():
        if "panic" not in line.lower():
            continue
        if line.startswith("[app] elf: open /usr/lib/rustlib/"):
            # A poll may end halfway through the library's name. Only drop
            # this identifier. A separate panic on the same line still wins.
            line = line.replace("/lib/libpanic", "/lib/library")
        if "panic" in line.lower():
            return True
    return False


def finished(log):
    """The serial device may make a partial status line visible to the host."""
    return (re.search(r"autorun3 elf-probe exit=-?\d+ ring3", log) is not None
            or has_panic(log))


def verify(suite, log):
    if log.count("UEFI entry reached") != 1 or has_panic(log):
        raise ValueError("expected exactly one boot without a panic")
    if (suite in ("chrome-dom", "chrome-frame", "chrome-http")
            and "FATAL:sandbox/linux/suid/client/setuid_sandbox_host.cc:" in log):
        raise ValueError("Chrome rejected the available Linux sandbox. See serial.log.")
    for marker in ["ring3: fault-kill ok=true", "elf: x86_64 syscall FS SSE OK ticks=",
                   "autorun3 elf-probe exit=0 ring3", *REQUIRED[suite]]:
        if marker not in log:
            raise ValueError("missing guest evidence: " + marker)
    if "elf: x86_64 syscall FS SSE OK ticks=0" in log:
        raise ValueError("the probe did not exercise timer preemption")
    if suite in ("v8", "v8-dom"):
        v8["timings"](log, dom=suite == "v8-dom")
    if suite == "process-pidfd":
        lines = log.splitlines()
        markers = REQUIRED[suite]
        if ([line for line in lines if line in markers] != markers
                or [line for line in lines if line.startswith("[app] elf: starting @offline")] != [markers[1]]):
            raise ValueError("inconsistent pidfd probe sequence")
    if suite in TELEGRAM_PROBES:
        profile, start, end = REQUIRED[suite]
        lines = log.splitlines()
        launches = [line for line in lines if line.startswith(
            ("[app] elf: starting @offline", "[app] elf: starting @telegram-frame"))]
        if (launches != [start] or lines.count(profile) != 1 or lines.count(end) != 1
                or not lines.index(profile) < lines.index(start) < lines.index(end)):
            raise ValueError("inconsistent Telegram probe sequence")
        if suite == "telegram-window":
            part = "\n".join(lines[lines.index(start)+1:lines.index(end)])
            sizes = re.findall(r"^\[app\] elf: Wayland surface width=(\d{1,4}) height=(\d{1,4}) rgb_bytes=(\d{1,8})$", part, re.M)
            if len(sizes) != 1:
                raise ValueError("expected one committed Telegram surface")
            width, height, length = map(int, sizes[0])
            if not (240 <= width <= 1280 and 160 <= height <= 720 and length == width * height * 3):
                raise ValueError("invalid Telegram surface dimensions")
            frame = graphics["read_frame"](part, "telegram")
            rgb, channels = graphics["pixels"](frame, expected=(width, height))
            if channels != 3 or len(rgb) != length or rgb == rgb[:3] * (width * height):
                raise ValueError("missing visible Telegram content")
            return frame
        if suite == "telegram-link":
            names = []
            for line in lines[lines.index(start)+1:lines.index(end)]:
                if " => " not in line:
                    continue
                item = re.fullmatch(
                    r"(?:\[app\] )?[ \t]*([^\s/]+) => "
                    r"/(?:usr/)?lib/x86_64-linux-gnu/\1 \(0x([0-9a-fA-F]{1,16})\)", line)
                if not item or not int(item[2], 16):
                    raise ValueError("invalid Telegram Desktop library path or address")
                names.append(item[1])
            if set(names) != TELEGRAM_LIBRARIES or len(names) != len(TELEGRAM_LIBRARIES):
                raise ValueError("incomplete Telegram Desktop library resolution")
    if suite == "zed-spec" and not re.search(
            r"(?m)^\[app\] Memory: [1-9]\d*(?:\.\d+)? [KMGT]iB\r?$", log):
        raise ValueError("the editor did not find guest RAM")
    if suite == "cargo" and "failed to save last-use data" in log:
        raise ValueError("Cargo could not lock the cache database")
    if suite == "memory-pie":
        reuse = re.findall(r"(?m)^\[app\] elf: private image reused_bytes=([0-9]{1,10})\r?$", log)
        if len(reuse) != 1 or not 8192 <= int(reuse[0]) <= 2 << 30 or int(reuse[0]) % 4096:
            raise ValueError("expected reused private executable pages")
    if suite in ("memory", "memory-pie") and not re.search(
            r"(?m)^\[app\] mprotect transitions 2500 elapsed_us [1-9][0-9]{0,15}\r?$", log):
        raise ValueError("invalid guest memory timing")
    if suite in CHROME_FRAMES:
        return chromium["verify"](log, graphics, CHROME_FRAMES[suite])
    if suite in SERVO_PAGES or suite in SERVO_SESSIONS:
        return graphics["verify"](log, live=suite in SERVO_SESSIONS,
                                  public=suite == "servo-https", media=suite == "servo-webm")


@contextlib.contextmanager
def parallel_server(port=18166):
    """Neither reply is sent until both connections have delivered their requests."""
    requests = set()
    lock = threading.Lock()
    ready = threading.Event()

    class Answer(socketserver.StreamRequestHandler):
        def handle(self):
            self.connection.settimeout(15)
            data = self.rfile.read(8192)
            if data not in (b"A" * 8192, b"B" * 8192):
                return
            with lock:
                requests.add(data[0])
                if len(requests) == 2:
                    ready.set()
            if ready.wait(15):
                self.wfile.write(bytes([data[0] + 1]) * 8192)

    with socketserver.ThreadingTCPServer(("127.0.0.1", port), Answer) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield server.server_address[1]
            if not ready.is_set():
                raise ValueError("two distinct overlapping guest requests required")
        finally:
            server.shutdown()
            worker.join()


@contextlib.contextmanager
def echo_server():
    """One deterministic loopback service reached only through QEMU user networking."""
    class Answer(socketserver.StreamRequestHandler):
        def handle(self):
            self.connection.settimeout(5)
            if self.rfile.readline(32) == b"orbita guest\n":
                self.wfile.write(b"reply 42\n")
                self.server.answered = True

    with socketserver.TCPServer(("127.0.0.1", 18164), Answer) as server:
        server.answered = False
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield
            if not server.answered:
                raise ValueError("no guest TCP request")
        finally:
            server.shutdown()
            worker.join()


def network_devices(suite, tcp=False):
    if tcp:
        if suite != "telegram-desktop":
            raise ValueError("isolated TCP test requires Telegram Desktop")
        # The socketpair is attached at process creation. No host IP stack.
        return []
    if suite in ("v8", "v8-dom"):
        return ["-nic", "none", "-device", "virtio-rng-pci"]
    if suite in TELEGRAM_PROBES or suite in ("process-pidfd", "telegram-desktop", "gdbus-desktop"):
        return ["-nic", "none"]
    return ["-netdev", "user,id=net", "-device", "e1000,netdev=net"]


def guest_timings(suite, log):
    if suite in ("v8", "v8-dom"):
        return v8["timings"](log, dom=suite == "v8-dom")
    browser = suite in CHROME_FRAMES or suite in ("chrome-dom", "chromium-dom", *CHROME_PROFILES)
    if not browser and suite not in (*TELEGRAM_PROBES, "telegram-desktop", "gdbus-desktop"):
        return None
    catalog = runpy.run_path(str(Path(__file__).with_name("elf-fixture.py")))["catalog"]
    if browser:
        return chromium["timings"](log, suite.split("-")[0], catalog,
                                   packages_only=suite in CHROME_PROFILES)
    parser = runpy.run_path(str(Path(__file__).with_name("elf_timings.py")))
    if suite == "telegram-desktop" and "[app] elf: ready profile=" in log:
        return parser["ready_timings"](log, catalog)
    measure = parser["package_timings"]
    profile = "gdbus" if suite == "gdbus-desktop" else "telegram"
    costs = measure(log, profile, catalog)
    if costs is None or "[app] elf: browser engine=" in log:
        raise ValueError(f"expected one {profile} package timing without a browser measurement")
    return costs


@contextlib.contextmanager
def guest_process(cmd, tcp, priority):
    link = (runpy.run_path(str(Path(__file__).with_name("desktop_tcp_peer.py")))["isolated"]()
            if tcp else contextlib.nullcontext())
    with link as fixture:
        fds, totals = (), None
        if tcp:
            fd, totals = fixture
            fds = (fd,)
            cmd = [*cmd, "-netdev", f"socket,id=link,fd={fd}", "-device", "e1000,netdev=link"]
        with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              pass_fds=fds, creationflags=priority) as proc:
            yield proc, totals


def cold_observations(timings, costs, medium):
    """Report the guest request separately from the observed client and its response."""
    import math
    early = medium and medium.get("header_before_open") is True
    opening = (("first_read", "first_transfer", "open") if early else
               ("open", "first_read", "first_transfer"))
    demand = medium and medium.get("mode") == "demand-libraries"
    if demand:
        if early or not costs.get("library_reads") or costs["library_reads"] != medium.get("phases"):
            raise ValueError("library timings require matching guest and block measurements")
        if (bool(medium.get("demand_primary")) != bool(costs.get("primary_pages"))
                or costs.get("primary_pages") != medium.get("primary_pages")
                or costs.get("primary_costs") != medium.get("primary_costs")):
            raise ValueError("executable paging requires matching fault counters")
        opening = ("open", "first_read", "inventory")
        if timings.get("launch_to_open", 0) > timings.get("launch_to_first_read", 0):
            opening = ("first_read", "open", "inventory")
    milestones = ("load", *opening, "base_files" if demand else "volume", "mapped", "frame",
                  "visible", "stable_controls", "input_repaint", "login")
    samples = [timings.get("launch_to_" + key) for key in milestones]
    if (not all(type(t) in (float, int) and math.isfinite(t) and t > 0 for t in samples)
            or samples != sorted(samples)):
        raise ValueError(f"missing or out-of-order cold launch observations: {samples}")
    admission = costs.get("admission_ns", {}).get("request")
    if (not medium or (not demand and not medium.get("first_bytes")) or not medium.get("read_bytes")
            or type(admission) is not int or admission < 1 or not costs.get("stop")):
        raise ValueError("an instrumented cold run requires disk, request and shutdown evidence")
    return dict(admission_ns=admission,
                visible_ms=timings["launch_to_visible"],
                stable_controls_ms=timings["launch_to_stable_controls"],
                responded_ms=timings["launch_to_input_repaint"],
                login_ms=timings["launch_to_login"])


def input_observations(timings, quick):
    """Validate the first button edges and the observed response on a single host clock."""
    import math
    keys = ("launch_to_stable_controls", "launch_to_input_down", "launch_to_input_up",
            "launch_to_input_repaint", "launch_to_login", "press_to_repaint",
            "release_to_repaint", "release_to_login")
    data = [timings.get(name) for name in keys]
    if not all(type(t) in (int, float) and math.isfinite(t) and t > 0 for t in data):
        raise ValueError("missing first click timestamps")
    stable, down, up, repaint, login, pressed, released, visible = data
    # Millisecond samples are individually rounded to the nearest microsecond.
    if (not stable <= down < up <= repaint <= login
            or any(abs(a - b - delta) > .00151 for a, b, delta in (
                (repaint, down, pressed), (repaint, up, released), (login, up, visible)))):
        raise ValueError("inconsistent first click timestamps")
    return dict(mode="short" if quick else "standard", target_to_down_ms=round(down - stable, 3),
                hold_ms=round(up - down, 3), release_to_repaint_ms=released,
                release_to_login_ms=visible)


def boot(args):
    timings, frame_events = {}, {}
    stats = getattr(args, "elf_stats", False)
    if stats and args.suite != "telegram-desktop":
        raise ValueError("--elf-stats requires telegram-desktop")
    native = getattr(args, "telegram_native", False)
    launcher = getattr(args, "telegram_launcher", False)
    tcp = getattr(args, "telegram_tcp", False)
    if tcp and (not native or not getattr(args, "telegram_settings", False)):
        raise ValueError("--telegram-tcp requires --telegram-native --telegram-settings")
    if launcher and not native:
        raise ValueError("--telegram-launcher requires --telegram-native")
    direct = native or getattr(args, "telegram_direct", False)
    if direct and (args.suite != "telegram-desktop" or stats):
        raise ValueError("--telegram-direct requires telegram-desktop without --elf-stats")
    preview = getattr(args, "telegram_preview", False)
    if preview and args.suite != "telegram-desktop":
        raise ValueError("--telegram-preview requires telegram-desktop")
    settings = getattr(args, "telegram_settings", False)
    keyboard = getattr(args, "telegram_keyboard", False)
    repeat = getattr(args, "telegram_relaunch", False)
    if repeat and not (native and launcher and settings):
        raise ValueError("--telegram-relaunch requires --telegram-native --telegram-launcher --telegram-settings")
    if keyboard and not (settings and native):
        raise ValueError("--telegram-keyboard requires --telegram-native --telegram-settings")
    if settings and args.suite != "telegram-desktop":
        raise ValueError("--telegram-settings requires telegram-desktop")
    record = getattr(args, "record_click", False)
    restore = getattr(args, "telegram_restore", False)
    cold = getattr(args, "require_cold", False)
    sector = getattr(args, "telegram_demand_sector", False)
    block = getattr(args, "telegram_demand_block", False)
    if block and any(getattr(args, "telegram_demand_" + key, False) for key in
                     ("libraries", "primary", "readonly", "cluster", "window512", "reuse", "shared_window")):
        raise ValueError("--telegram-demand-block selects the full direct reader")
    shared = block or sector or getattr(args, "telegram_demand_shared_window", False)
    window = shared or getattr(args, "telegram_demand_window512", False)
    reuse = shared or getattr(args, "telegram_demand_reuse", False)
    cluster = window or reuse or getattr(args, "telegram_demand_cluster", False)
    borrow = block or sector or getattr(args, "telegram_demand_borrow", False)
    if borrow and not cluster:
        raise ValueError("--telegram-demand-borrow requires a clustered demand profile")
    readonly = cluster or getattr(args, "telegram_demand_readonly", False)
    primary = readonly or getattr(args, "telegram_demand_primary", False)
    demand = primary or getattr(args, "telegram_demand_libraries", False)
    if demand and (not cold or tcp):
        raise ValueError("demand paging requires --require-cold and offline networking")
    quick = getattr(args, "telegram_quick_input", False)
    if quick and not cold:
        raise ValueError("--telegram-quick-input requires --require-cold")
    if tcp and (restore or preview or record or repeat):
        raise ValueError("--telegram-tcp needs a single session without restore or preview")
    if cold and (not (native and launcher and settings) or restore or preview or record or repeat):
        raise ValueError("--require-cold needs one fresh launcher run with Settings and no recording")
    if restore and not (native and launcher and settings and not record):
        raise ValueError("--telegram-restore needs --telegram-native --telegram-launcher "
                         "--telegram-settings without --record-click")
    if record and args.suite != "telegram-desktop":
        raise ValueError("--record-click requires telegram-desktop")
    if record and not shutil.which("ffmpeg"):
        raise ValueError("--record-click requires ffmpeg")
    for source in [args.kernel, args.packages, args.code, args.variables]:
        if not source.is_file() or "," in str(source):
            raise ValueError("expected a regular image file with no comma in path")
    base = args.output.resolve()
    if "," in str(base):
        raise ValueError("comma in output path")
    base.mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix=args.suite + "-", dir=base))
    boot_dir = out / "esp/EFI/BOOT"
    boot_dir.mkdir(parents=True)
    shutil.copyfile(args.kernel, boot_dir / "BOOTX64.EFI")
    shutil.copyfile(args.variables, out / "vars.fd")
    shutil.copyfile(args.packages, out / "package.img")
    # Kernel ring-3 autorun requires a mounted OrbitaFS volume. Empty
    # media are deliberately never formatted by the guest at boot.
    create_orbitafs(out / "scratch.img", 64)
    serial = out / "serial.log"
    cmd = [args.qemu, "-machine", "q35", "-m", str(args.memory), "-smp", str(args.cpus),
           "-cpu", "host" if args.accel == "kvm" else "max", "-accel", args.accel, "-display", "none", "-no-reboot",
           "-serial", f"file:{serial}", "-qmp", "stdio", "-device", "virtio-tablet-pci",
           *network_devices(args.suite, tcp),
           "-drive", f"format=raw,if=none,id=d,file={out/'scratch.img'}",
           "-device", "ich9-ahci,id=storage", "-device", "ide-hd,drive=d,bus=storage.0",
           "-drive", f"format=raw,if=none,id=p,file={out/'package.img'}",
           "-device", "ide-hd,drive=p,bus=storage.1",
           "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
           "-drive", f"if=pflash,format=raw,file={out/'vars.fd'}",
           "-drive", f"format=raw,file=fat:rw:{out/'esp'}"]
    if args.suite in ("telegram-desktop", "gdbus-desktop"):
        cmd += ["-fw_cfg", "opt/ovmf/XResolution,string=1920",
                "-fw_cfg", "opt/ovmf/YResolution,string=1080", "-device", "virtio-rng-pci"]
    print("Guest log", serial, flush=True)
    start = time.monotonic()
    peer = echo_server() if args.suite == "tcp" else contextlib.nullcontext()
    if args.suite == "tcp-parallel":
        peer = parallel_server()
    if args.suite in ("servo-http", "servo-navigation"):
        peer = graphics["serve"](navigation=args.suite == "servo-navigation")
    if args.suite in ("chromium-http", "chrome-http"):
        peer = chromium["serve"]()
    priority = getattr(subprocess, "BELOW_NORMAL_PRIORITY_CLASS", 0)
    with peer, guest_process(cmd, tcp, priority) as (proc, received):
        try:
            qmp = helper["Qmp"](proc.stdout, proc.stdin)
            if args.suite in ("telegram-desktop", "gdbus-desktop"):
                desktop = runpy.run_path(str(Path(__file__).with_name("elf_telegram.py")))
                try:
                    medium = {"device": "p"} if native and launcher else None
                    if demand:
                        medium["mode"] = "demand-libraries"
                        if primary:
                            medium["demand_primary"] = True
                        if readonly:
                            medium["demand_readonly"] = True
                        if cluster:
                            medium["demand_cluster"] = True
                        if window:
                            medium["demand_window512"] = True
                        if borrow:
                            medium["demand_borrow"] = True
                        if sector:
                            medium["demand_sector"] = True
                        if block:
                            medium["demand_block"] = True
                        if reuse:
                            medium["demand_reuse"] = True
                    log = desktop["desktop"](qmp, out, serial, helper, args.timeout,
                                             args.suite.removesuffix("-desktop"),
                                             timings=timings, stats=stats, settings=settings,
                                             record=record, preview=preview, direct=direct,
                                             native=native, launcher=launcher, tcp=tcp, keyboard=keyboard,
                                             restore=restore, medium=medium, require_cold=cold,
                                             quick_input=quick, frame_events=frame_events)
                    if repeat:
                        # Keep QEMU and all disks alive. Only events after the
                        # first teardown can count for the second process.
                        second = out / "relaunch"
                        second.mkdir()
                        more, second_frames = {}, {}
                        again = desktop["desktop"](
                            qmp, second, serial, helper, args.timeout, timings=more,
                            native=True, launcher=True, settings=True, keyboard=keyboard,
                            offset=len(log), restore=restore, frame_events=second_frames)
                        pair = desktop["relaunch_measurements"](log, again, keyboard=keyboard)
                        pair["host_timings_ms"] = more
                        desktop["publish_frames"](pair, second_frames)
                except Exception:
                    if proc.poll() is None:
                        qmp.call("screendump", filename=str(out / "failure.ppm"))
                    raise
                png = None
            else:
                log = helper["wait_for"](serial, args.timeout, finished, args.suite)
                png = verify(args.suite, log)
            if args.suite == "v8-dom":
                _, packets = v8["dom_results"](log)
                for state, data in packets.items():
                    (out / f"v8-{state}.json").write_bytes(data)
            if png is not None:
                name = "telegram" if args.suite == "telegram-window" else "servo"
                filename = CHROME_FRAMES.get(args.suite, name) + ".png"
                (out / filename).write_bytes(png)
        finally:
            if proc.poll() is None:
                proc.terminate()
    report = dict(suite=args.suite, elapsed_s=round(time.monotonic() - start, 3),
                  accelerator=args.accel, cpus=args.cpus, memory_mib=args.memory,
                  checks=REQUIRED[args.suite])
    if timings:
        report["host_timings_ms"] = timings
        desktop["publish_frames"](report, frame_events)
        report["elf_stats"] = stats
        if direct:
            report["telegram_direct"] = True
        if settings:
            report["telegram_settings_closed"] = True
        if preview:
            report["telegram_preview_capture"] = "dock.ppm"
        if record:
            report["telegram_click_recording"] = "welcome-click.mp4"
    if native:
        report["telegram_native"] = True
        if medium is not None:
            report["launch_medium"] = medium
        costs = desktop["native_measurements"](log, settings, launcher, tcp, keyboard,
                                                demand_medium=medium if demand else None)
        report["checks"] = desktop["native_checks"](
            tcp, compact=costs.get("admission_format") == "TG1", demand=demand)
        if cold:
            report["cold_launch"] = cold_observations(timings, costs, medium)
            report["first_click"] = input_observations(timings, quick)
        if keyboard:
            report["telegram_keyboard"] = "dismissed Settings with Escape, reopened with pointer"
        if tcp:
            report["telegram_tcp"] = "isolated Ethernet peer, no external forwarding"
            report["local_peer"] = received
            sent = costs["tcp_stop"]
            if (not received["established"] or not received["data"] or not sent["connected"]
                    or not 0 < received["data"] <= sent["sent"]):
                raise ValueError(f"no confirmed TCP payload on isolated link: {received}, {sent}")
        if launcher:
            report["telegram_launcher"] = "launcher.ppm"
            report["telegram_confirm"] = "network button release" if tcp else "enter"
        if restore:
            report["telegram_dock_restore"] = ["first-visible.ppm", "minimized.ppm", "restored.ppm"]
        if repeat:
            report["relaunch"] = pair
    else:
        costs = guest_timings(args.suite, log)
    if costs is not None:
        report["guest_timings"] = costs
    (out / "result.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(json.dumps(report))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", choices=sorted(REQUIRED))
    for name in ("kernel", "packages", "code", "variables"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/elf-proof"))
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--accel", default="tcg")
    parser.add_argument("--cpus", type=int, default=4)
    parser.add_argument("--memory", type=int, default=2048)
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--elf-stats", action="store_true",
                        help="collect aggregate ABI and Wayland counters in telegram-desktop")
    parser.add_argument("--telegram-native", action="store_true",
                        help="require the kernel-owned Telegram process and no adapter package")
    parser.add_argument("--telegram-tcp", action="store_true",
                        help="exercise native outgoing TCP with an isolated NIC and no external network")
    parser.add_argument("--telegram-launcher", action="store_true",
                        help="open registered Telegram from search, using the network button only with --telegram-tcp")
    parser.add_argument("--telegram-direct", action="store_true",
                        help="run bg telegram without installing the adapter on the prepared disk")
    parser.add_argument("--telegram-settings", action="store_true",
                        help="also open Settings after the offline welcome and close the Orbita window")
    parser.add_argument("--telegram-restore", action="store_true",
                        help="minimize and visually verify the same offline client via its dock icon")
    parser.add_argument("--telegram-relaunch", action="store_true",
                        help="close and relaunch via the menu without rebooting, compare guest timings")
    parser.add_argument("--telegram-keyboard", action="store_true",
                        help="dismiss Telegram Settings with Escape, then reopen and use its close button")
    parser.add_argument("--telegram-preview", action="store_true",
                        help="also capture hover over the active offline client in the dock")
    parser.add_argument("--telegram-demand-block", action="store_true",
                        help="verify the direct reader publishes full eligible pages from one digest")
    parser.add_argument("--telegram-demand-borrow", action="store_true",
                        help="also check direct publication from a verified block in a clustered profile")
    lazy = parser.add_mutually_exclusive_group()
    lazy.add_argument("--telegram-demand-sector", action="store_true",
                      help="check the direct reader with one completed AHCI command per sector span")
    lazy.add_argument("--telegram-demand-shared-window", action="store_true",
                      help="verify both immutable leaf reuse and return of the larger block window")
    lazy.add_argument("--telegram-demand-window512", action="store_true",
                      help="verify that the larger cold window is trimmed at the first frame")
    lazy.add_argument("--telegram-demand-reuse", action="store_true",
                      help="also require the counts of shared, immutable executable or read-only leaves")
    lazy.add_argument("--telegram-demand-cluster", action="store_true",
                      help="require clustered page publication from a verified block")
    lazy.add_argument("--telegram-demand-readonly", action="store_true",
                      help="also require separate counters for read-only data pages")
    lazy.add_argument("--telegram-demand-primary", action="store_true",
                      help="verify offline faults and disk reads for the primary executable and libraries")
    lazy.add_argument("--telegram-demand-libraries", action="store_true",
                        help="require verified library reads on demand on an offline AHCI cold boot")
    parser.add_argument("--require-cold", action="store_true",
                        help="require test-kit sector counts, admission, client, input and clean exit")
    parser.add_argument("--telegram-quick-input", action="store_true",
                        help="cold proof with one short welcome click after target calibration")
    parser.add_argument("--record-click", action="store_true",
                        help="record the offline Telegram click with ffmpeg, without audio")
    boot(parser.parse_args())


if __name__ == "__main__":
    main()
