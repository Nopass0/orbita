"""Local-only visual check of the system browser, the V8 process and Vue."""
from pathlib import Path
import re
import runpy
import time

PORT = 18167
BASE = f"http://10.0.2.2:{PORT}"
ROUTE = "/v8"
ARTICLE = "/article"
FIRST = "/v8/41"
SECOND = "/v8/42"
PINNED = "desktop: v8 runtime pinned"
STARTED = "desktop: v8 worker started"
COMMITTED = "desktop: v8 reply committed"
FAILED = "desktop: v8 worker stopped"
INSPECTOR = "desktop: v8 local inspector available"
PAUSE = "desktop: v8 inspector pause requested"
CONTINUE = "desktop: v8 inspector continued"
STEPPING = "desktop: v8 stack stepping available"
INTO = "desktop: v8 inspector step into"
OUT = "desktop: v8 inspector step out"
PAGE = b"""<!doctype html><html lang="ru">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Orbita / V8</title></head>
<body><div id="app"></div><script src="/vue.js"></script><script src="/counter.js"></script></body>
</html>"""


def large_source(code, *, extended=False):
    """Exercise a large script. Its visible effects require the final source."""
    size = 8 * 1024 * 1024 if extended else 3584 * 1024
    if not 0 < len(code) < size - 5:
        raise ValueError("unexpected counter size")
    return b"/*" + b"." * (size - len(code) - 5) + b"*/\n" + code


MODULE_PATHS = ["/modules/start.mjs", "/modules/seed.mjs", "/modules/check.mjs"]
MODULES_PINNED = "desktop: v8 module protocol enabled"


def graph(counter):
    """Every visible state depends on successful V8 module evaluation."""
    page = PAGE.replace(b'<script src="/counter.js">',
                        b'<script type="importmap">{"imports":{"counter":"/modules/start.mjs",'
                        b'"private":null}}</script><script type="module" src="/counter.js">')
    app = b"""
        import {start} from 'counter';
        if (!import.meta.url.endsWith('/counter.js') || start() !== 41) throw Error('module');
        const again = await import('./modules/start.mjs');
        const check = await import('./modules/check.mjs');
        const blocked = await import('private').then(() => false, () => true);
        if (!blocked || again.start !== start || check.default !== 42) throw Error('identity');
    """
    top = b"""
        import {seed} from './seed.mjs';
        export function increment(x) { return x + 1; }
        export function start() { return seed(); }
    """
    seed = b"""
        import {increment} from './start.mjs';
        export function seed() {
            if (!import.meta.url.endsWith('/modules/seed.mjs')) throw Error('referrer');
            return increment(39) + 1;
        }
    """
    last = b"import {start} from 'counter'; export default start() + 1;"
    # Preserve the pin on the original counter. Change only the approved
    # fixture's visible label after all module assertions have passed.
    return page, app + counter.replace(b"Orbita  /  V8", b"V8  /  ES Modules"), (top, seed, last)


def message_source(code):
    """Both acknowledgments require async same-origin delivery of a clone."""
    receipt = b'fetch("/v8/" + value);'
    if code.count(receipt) != 1:
        raise ValueError("unexpected counter acknowledgment")
    return code.replace(receipt, b"""
        const packet = { value };
        let ready = false;
        window.addEventListener("message", function(e) {
            if (ready && e instanceof MessageEvent && e.source === window &&
                e.origin === "http://10.0.2.2:18167" && e.data !== packet &&
                e.data.value === value && e.ports.length === 0)
                fetch("/v8/" + value);
        }, { once: true });
        self.postMessage({ value: "wrong port" }, "http://10.0.2.2:18168");
        top.postMessage(packet, { targetOrigin: document.URL + "#ack" });
        packet.value = "changed";
        Promise.resolve().then(() => { ready = true; });
    """)


def sources(path, route=ROUTE, large=False, modules=False, messages=False, *, extended=False):
    builder = runpy.run_path(str(Path(__file__).with_name("v8-fixture.py")))
    # Only the pinned local UMD script and the reviewed component are served.
    code = builder["dom_sources"](path)
    if messages:
        code["counter"] = message_source(code["counter"])
    if large or extended:
        code["counter"] = large_source(code["counter"], extended=extended)
    page, extra = PAGE, {}
    if modules:
        if large or extended:
            raise ValueError("the module fixture cannot contain a large classic script")
        page, code["counter"], components = graph(code["counter"])
        extra = {key: ("text/javascript; charset=utf-8", body)
                 for key, body in zip(MODULE_PATHS, components, strict=True)}
    return {
        **extra,
        route: ("text/html; charset=utf-8", page),
        "/vue.js": ("text/javascript; charset=utf-8", code["framework"]),
        "/counter.js": ("text/javascript; charset=utf-8", code["counter"]),
        FIRST: ("text/plain", b"ok"),
        SECOND: ("text/plain", b"ok"),
    }


def evidence(log, seen, route=ROUTE, modules=False):
    if (log.count("UEFI entry reached") != 1 or "PANIC" in log
            or log.count(PINNED) != 1 or log.count(STARTED) != 1 or COMMITTED not in log
            or not log.index(PINNED) < log.index(STARTED) < log.index(COMMITTED)
            or FAILED in log):
        raise RuntimeError("missing a successful isolated V8 process")
    if modules and log.count(MODULES_PINNED) != 1:
        raise RuntimeError("no V8 module capability")
    requests = MODULE_PATHS if modules else []
    if (len(seen) != 5 + len(requests) or seen[0] != route
            or sorted(seen[1:3]) != ["/counter.js", "/vue.js"]
            or seen[3:] != [*requests, FIRST, SECOND]):
        raise RuntimeError("expected one local navigation and two confirmed Vue updates")


def timings(arrivals, gesture, route=ROUTE):
    """Wall-clock network observations, excluding screenshot/settle waits."""
    begin, first, second = (arrivals[p] for p in (route, FIRST, SECOND))
    scripts = max(arrivals["/counter.js"], arrivals["/vue.js"])
    if not (begin <= scripts <= first <= gesture <= second):
        raise RuntimeError("Vue update arrived outside the input interval")
    return ((first - begin) / 1e6, (first - scripts) / 1e6, (second - gesture) / 1e6)


def check(tap, server, command, capture, serial, base, wait_for, center, area):
    if base != BASE:
        raise RuntimeError("the V8 probe requires the fixed guest-only route")
    route = server.v8_route
    command(base + route)
    wait_for(server, FIRST, serial, timeout=180)
    before = capture("v8-before")
    blue = (36, 79, 212)
    area(before, blue, 4500)
    if SECOND in server.seen:
        raise RuntimeError("Vue updated before input")
    target = center(before, blue, covered=True)
    gesture = time.monotonic_ns()
    tap(*target)
    wait_for(server, SECOND, serial, timeout=100)
    after = capture("v8-after")
    area(after, (8, 125, 100), 4500)
    evidence(serial.read_text(errors="replace"), server.seen, route, server.v8_modules)
    if server.v8_modules:
        print("BROWSER_V8_MODULES_PASS import map, cycle, import.meta, dynamic import, await, denial",
              flush=True)
    if getattr(server, "v8_messages", False):
        print("BROWSER_V8_MESSAGES_PASS same-window clone, origin port, microtasks", flush=True)
    mounted, scripts, clicked = timings(server.v8_times, gesture, route)
    print(f"BROWSER_V8_MS request_to_mount={mounted:.3f} "
          f"last_script_request_to_mount={scripts:.3f} "
          f"gesture_to_update={clicked:.3f}", flush=True)
    print("BROWSER_V8_PASS isolated V8, Vue 3.5.13, two broker requests, click 41 to 42",
          flush=True)


def direct_evidence(log, documents):
    """Require one real kernel image and one first reply per live document."""
    direct = "desktop: v8 direct image entered"
    if (documents < 1 or log.count("UEFI entry reached") != 1 or "PANIC" in log
            or log.count(PINNED + " (direct ORBIMG)") != 1
            or log.count(STARTED) != documents or log.count(direct) != documents
            or log.count(COMMITTED + " (direct ORBIMG)") != documents or FAILED in log
            or "native: unsupported syscall" in log):
        raise RuntimeError("expected independent native V8 documents")
    # Production kernels omit timing counters. A test kernel emitting the
    # first such record must account for every document, including a reload.
    receipt = "desktop: v8 first reply"
    timed = receipt in log
    pids = set()
    marker = 0
    for _ in range(documents):
        for text in (STARTED, direct, COMMITTED + " (direct ORBIMG)"):
            marker = log.find(text, marker)
            if marker == -1:
                raise RuntimeError("worker started or committed out of order")
            marker += len(text)
        if timed:
            pos = log.find(receipt, marker)
            next_start = log.find(STARTED, marker)
            if pos < 0 or 0 <= next_start < pos:
                raise RuntimeError("missing first V8 reply counters for this document")
            record = re.fullmatch(receipt + r" pid=(\d+) elapsed_ms=(\d+) ticks=(\d+) yields=(\d+)",
                                  log[pos:].splitlines()[0])
            if not record:
                raise RuntimeError("malformed V8 reply counters")
            pid, elapsed, ticks, yields = map(int, record.groups())
            if not pid or pid in pids or yields > ticks:
                raise RuntimeError("inconsistent V8 process or scheduler counters")
            pids.add(pid)
            marker = pos + len(record[0])
    if timed and log.count(receipt) != documents:
        raise RuntimeError("unexpected extra V8 reply counters")


def shared_evidence(log):
    """Check page lifetime, the two distinct private roots and their real frame costs."""
    stopped = FAILED + " exit=125"
    # The kernel's deliberate boot-time isolation test takes a page fault
    # before the browser is started. Any such fault in our workers is fatal.
    active = log.partition(STARTED)[2]
    if (log.splitlines().count(stopped) != 2 or "paging: rejected" in active
            or "paging: skipped" in active or "page fault" in active.lower()):
        raise RuntimeError("expected two clean cancellations and no paging errors")
    direct_evidence(log.replace(stopped, ""), 2)
    events = []
    sizes = []
    costs = []
    before = None
    for line in log.splitlines():
        if line.startswith("web-online: v8 memory "):
            if before is not None or not re.fullmatch(r"web-online: v8 memory [1-9]\d* [1-9]\d* 1", line):
                raise RuntimeError("invalid or denied V8 admission")
            before = int(line.split()[3])
            events.append("admitted")
        elif line.startswith("desktop: v8 resources "):
            if before is None or not re.fullmatch(
                    r"desktop: v8 resources pid=[1-9]\d* frames=[1-9]\d* heap=[1-9]\d*", line):
                raise RuntimeError("missing V8 frame total")
            costs.append(before - int(line.split()[4].split("=")[1]))
            before = None
            events.append("reply")
        elif line == stopped:
            events.append("stop")
        elif line.startswith(("desktop: v8 published ", "desktop: v8 reused ", "desktop: v8 retired ")):
            m = re.fullmatch(r"desktop: v8 (published|reused|retired) pages=([1-9]\d*)", line)
            if not m:
                raise RuntimeError("bad immutable page count")
            events.append(m[1])
            sizes.append(int(m[2]))
    if (events[:6] != ["admitted", "published", "reply", "admitted", "reused", "reply"]
            or events[6:] not in (["stop", "stop", "retired"], ["stop", "retired", "stop"])
            or len(set(sizes)) != 1 or not 0 < costs[1] < sizes[0] <= costs[0]):
        raise RuntimeError(f"inconsistent shared V8 leaf lifetime: {events}, {sizes}, {costs}")
    return sizes[0], costs


def _wait_for_drop(serial, count, retired):
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        log = serial.read_text(errors="replace")
        stops = log.count(FAILED + " exit=125")
        drops = log.count("desktop: v8 retired pages=")
        if "PANIC" in log or stops > count or drops > retired:
            raise RuntimeError("V8 worker or page lifetime ended prematurely")
        if (stops, drops) == (count, retired):
            return log
        time.sleep(0.1)
    raise RuntimeError("V8 worker was not retired")


def second_tab(key, settle, tap, server, command, capture, serial, base, wait_for, center, area):
    """Check two live counters, tab switching and a distinct second click."""
    direct_evidence(serial.read_text(errors="replace"), 1)
    key("ctrl", "t")
    settle(2)
    key("ctrl", "l")
    settle(1)
    command(base + ROUTE)
    wait_for(server, FIRST, serial, timeout=180, count=2)
    blue, green = (36, 79, 212), (8, 125, 100)
    before = capture("v8-second")
    area(before, blue, 4500)
    direct_evidence(serial.read_text(errors="replace"), 2)
    key("ctrl", "1")
    settle(2)
    area(capture("v8-first-retained"), green, 4500)
    share = getattr(server, "v8_shared", False)
    if share:
        # The original owner must be gone before exercising the survivor.
        key("ctrl", "w")
        _wait_for_drop(serial, 1, 0)
    else:
        key("ctrl", "2")
    settle(2)
    again = capture("v8-second-retained")
    area(again, blue, 4500)
    tap(*center(again, blue, covered=True))
    wait_for(server, SECOND, serial, timeout=100, count=2, closed_v8=1 if share else 0)
    area(capture("v8-second-clicked"), green, 4500)
    if [p for p in server.seen if p in (FIRST, SECOND)] != [FIRST, SECOND, FIRST, SECOND]:
        raise RuntimeError("unexpected counter update while switching tabs")
    if share:
        # Keep a blank tab so Ctrl+W tears down only the remaining document.
        key("ctrl", "t")
        settle(2)
        key("ctrl", "1")
        settle(2)
        area(capture("v8-last-owner"), green, 4500)
        key("ctrl", "w")
        pages, costs = shared_evidence(_wait_for_drop(serial, 2, 1))
        print(f"BROWSER_V8_SHARED_PASS pages={pages} first={costs[0]} second={costs[1]}", flush=True)
    else:
        direct_evidence(serial.read_text(errors="replace"), 2)
    print("BROWSER_V8_TABS_PASS two concurrent ORBIMG processes, two independent clicks", flush=True)

def _reload(log):
    """Only the old, already committed document is cancelled by F8."""
    cancelled = FAILED + " exit=125"
    start = log.find(COMMITTED + " (direct ORBIMG)")
    if start < 0:
        return log
    end = log.find("desktop: v8 direct image entered", start)
    if end < 0:
        end = len(log)
    segment = log[start:end]
    if segment.splitlines().count(cancelled) != 1:
        return log
    return log[:start] + segment.replace(cancelled, "", 1) + log[end:]


def inspector_evidence(log, stops):
    """The normal load and debugger reload both own a direct V8 process."""
    direct_evidence(_reload(log), 2)
    if log.count(INSPECTOR) != 1 or stops < 1:
        raise RuntimeError("no local inspector")
    first = log.index("desktop: v8 direct image entered")
    second = log.index("desktop: v8 direct image entered", first + 1)
    events = [line.strip() for line in log.splitlines() if line.strip() in (PAUSE, CONTINUE)]
    if PAUSE in log[:second] or events != [PAUSE, CONTINUE] * stops:
        raise RuntimeError(f"unexpected V8 pause/resume sequence {events!r}")


def depth_evidence(log):
    """Match commands to their own pauses. Never log page data."""
    inspector_evidence(log, 4)
    events = [line.strip() for line in log.splitlines()
              if line.strip() in (STEPPING, PAUSE, CONTINUE, INTO, OUT)]
    expected = [STEPPING, PAUSE, INTO, CONTINUE, PAUSE, INTO, CONTINUE,
                PAUSE, OUT, CONTINUE, PAUSE, CONTINUE]
    if events != expected:
        raise RuntimeError(f"unexpected V8 stack stepping order {events!r}")


def wait_for_inspector(serial, count, timeout=100):
    """A slow cold start must not turn a resume key into a reload."""
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        log = serial.read_text(errors="replace")
        if "PANIC" in log or log.count("UEFI entry reached") > 1 or FAILED in _reload(log):
            raise RuntimeError("V8 debugger worker stopped")
        if log.count(PAUSE) >= count:
            return
        time.sleep(0.1)
    raise TimeoutError(f"missing V8 pause {count}")
