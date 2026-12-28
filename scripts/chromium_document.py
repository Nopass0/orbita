"""Fixed offline page for a real Chromium renderer and pointer round trip."""
from urllib.parse import quote


# A single data URL with no filesystem, storage or network dependency. Lower
# case hex escapes also work with the guest's default terminal key map.
BODY = """<body style="height:100vh;background:teal" onclick="this.style.background='tomato'">orbita"""
URL = "data:text/html," + quote(BODY, safe=":/=.,").lower()
INITIAL = (0, 128, 128)
CLICKED = (255, 99, 71)


def coverage(shot, expected):
    """Sample the document interior, excluding browser UI and the pointer."""
    if shot[:2] != (1920, 1080) or len(shot[2]) != 1920 * 1080 * 3:
        raise ValueError("invalid renderer capture")
    rgb = shot[2]
    hit = count = 0
    for y in range(446, 721, 9):
        for x in range(616, 1305, 9):
            if abs(x - 960) < 35 and abs(y - 550) < 100:
                continue
            i = 3 * (1920 * y + x)
            hit += all(abs(rgb[i + c] - expected[c]) <= 6 for c in range(3))
            count += 1
    return round(hit / count, 5)


def prove(page):
    """Both independent captures must show the expected DOM transition."""
    if not isinstance(page, dict) or page.get("clicked") is not True:
        return False
    for key in ("initial", "after"):
        if type(page.get(key)) is not float or not .95 <= page[key] <= 1:
            return False
    return type(page.get("response_ms")) is int and 0 < page["response_ms"] <= 180_000
