"""Exercise a same-origin POST and native HTML indicators in a fresh V8 tab."""
import json

from web_v8 import direct_evidence

WIDTH = 256
BUTTON = 9, 104, 95
# Both default palettes are accepted. Check only the stable solid interiors.
DANGER = (255, 122, 110), (179, 38, 30)
SUCCESS = (76, 195, 138), (11, 122, 79)
ACCENT = (35, 98, 229), (7, 95, 202)
BODY = "π".encode("utf-8") * 6144


def prepare(server, folder):
    server.sources = {
        "/indicators": ("text/html; charset=utf-8", (folder / "indicators.html").read_bytes()),
        "/sample": ("application/json", b'{"power":75,"count":9}'),
        "/ready": ("text/plain", b"ready"),
        "/updated": ("text/plain", b"updated"),
    }
    # Site.do_POST checks the Origin, Content-Type, length and every body
    # byte before serving. A GET for this route must never return the JSON.
    server.posts = {"/sample": ("text/plain;charset=UTF-8", BODY)}


def measure(screen, center, updated):
    """Locate two distinct bars above the button. Neither can satisfy both tests."""
    w, h, rgb = screen
    if len(rgb) != 3 * w * h:
        raise ValueError("invalid framebuffer")
    x, y = center
    left = x - WIDTH // 2
    if left < 0 or left + WIDTH > w or not 0 < y < h:
        raise ValueError("button outside viewport")
    expected = WIDTH * (3 if updated else 1) // 4

    def bar(colors):
        lines = []
        for row in range(max(0, y - 330), y):
            at = (row * w + left) * 3
            data = rgb[at:at + WIDTH * 3]
            for r, g, b in colors:
                # Rounded ends can trim a few pixels from an interior row.
                if (abs(data[60] - r) > 4 or abs(data[61] - g) > 4 or abs(data[62] - b) > 4):
                    continue
                run = [i // 3 for i in range(0, len(data), 3)
                       if abs(data[i] - r) <= 4 and abs(data[i + 1] - g) <= 4
                       and abs(data[i + 2] - b) <= 4]
                if (len(run) >= expected - 12 and run[0] <= 8
                        and abs(run[-1] + 1 - expected) <= 8 and run[-1] - run[0] + 1 == len(run)):
                    lines.append((row, len(run)))
                break
        if len(lines) < 4 or lines[-1][0] - lines[0][0] > 24:
            raise AssertionError(f"missing or ambiguous {expected}px indicator at {center}: {lines[:3]}")
        return lines[0][0], max(n for _, n in lines)

    progress, width = bar(ACCENT)
    meter, fill = bar(SUCCESS if updated else DANGER)
    if progress + 30 >= meter:
        raise AssertionError("unexpected indicator order")
    return {"progress_px": width, "meter_px": fill, "meter": "good" if updated else "critical"}


def check(tap, server, command, capture, serial, base, wait_for, center, settle, out):
    command(base + "/indicators")
    wait_for(server, "/ready", serial, timeout=180)
    settle(3)
    before = capture("indicators-ready")
    target = center(before, BUTTON, covered=True)
    start = measure(before, target, False)
    if server.seen != ["/indicators", "/ready"]:
        raise AssertionError("a request escaped before the click")
    tap(*target)
    wait_for(server, "/updated", serial, timeout=150)
    settle(3)
    finish = measure(capture("indicators-updated"), target, True)
    if server.seen != ["/indicators", "/ready", "/sample", "/updated"]:
        raise AssertionError("unexpected indicator traffic")
    direct_evidence(serial.read_text(errors="replace"), 1)
    result = {"post_bytes": len(BODY), "before": start, "after": finish}
    (out / "indicators.json").write_text(json.dumps(result, indent=2) + "\n")
    print("BROWSER_V8_INDICATORS_PASS", result, flush=True)
