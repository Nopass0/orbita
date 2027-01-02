"""Verify the protected execution trace, saved APK and visible rows on Orbita Phone."""
import hashlib
import json
from pathlib import Path
import runpy

import arm_fixture
import check_android_native

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
android, require, tap = release["android"], release["require"], release["tap"]
fraction, SHEET = android["fraction"], android["SHEET"]


def events(text, arm):
    if arm:
        return [tuple(map(int, event.groups())) for line in text.splitlines()
                if (event := arm_fixture.EVENT.fullmatch(line))]
    return [tuple(map(int, m.groups()[1:4])) for m in check_android_native.ENTRY.finditer(text)]


def audit(text, arm, expected):
    """Check the complete prefix, including boot isolation and approval."""
    check = arm_fixture.check_native if arm else check_android_native.check
    check(text, review_only=not expected)
    other = check_android_native.PREFIX if arm else "ARM64 APK "
    require(other not in text, "mixed native targets")
    records = events(text, arm)
    require(tuple(r[1:] for r in records) == expected,
            f"unexpected native APK events, expected {expected}, got {records}")
    require(len({r[0] for r in records}) <= 1, "native text span changed")
    return records


def glyphs(frame, y, *, text_view=False):
    """Remove row tint and vertical position before comparing glyphs."""
    # A plain TextView starts at the card inset. Read its row colour
    # inside the left gutter, before the first glyph. Button captions
    # remain centred and keep their original search region.
    start, end = (32, 448) if text_view else (86, 394)
    points = set()
    for row in range(y - 17, y + 21):
        offset = 3 * (480 * row + start) + 1
        paper = frame[offset]
        for x, sample in enumerate(frame[offset:offset + 3 * (end - start):3], start):
            if abs(sample - paper) > 62:
                points.add((x, row))
    if len(points) < 120:
        return None
    left = min(x for x, _ in points)
    right = max(x for x, _ in points)
    if text_view:
        if not 41 <= left <= 46:
            return None
    elif abs(left + right - 479) > 16:
        return None
    top = min(row for _, row in points)
    return right - left + 1, {(x, row - top) for x, row in points}


def visible(frame, screen, status, previous, *, rows, widths, text_view=False):
    """Require every expected label and reuse its first observed mask."""
    y, buttons = rows[screen]
    found = {}
    for i, label in enumerate((status,) + buttons):
        value = glyphs(frame, y if i == 0 else y + 54 + 62 * (i - 1),
                       text_view=text_view and i == 0)
        if value is None:
            return None
        span, mask = value
        low, high = widths[label]
        if not low <= span <= high:
            return None
        if label in previous and len(previous[label] ^ mask) > len(previous[label]) // 5:
            return None
        found[label] = mask
    return found


def open_controls(frame):
    """Recognize the installed card's Open button and removal icon at 480x1040."""
    if len(frame) != 480 * 1040 * 3:
        return None

    def pixel(x, y):
        pos = 3 * (y * 480 + x)
        return frame[pos:pos + 3]

    tint = pixel(248, 944)
    if tint not in (bytes((39, 84, 209)), bytes((35, 98, 229))) or pixel(430, 944) != tint:
        return None
    label = {(x, y) for y in range(932, 958) for x in range(226, 454) if min(pixel(x, y)) > 160}
    trash = {(x, y) for y in range(932, 958) for x in range(175, 201) if min(pixel(x, y)) > 160}
    if not 120 <= len(label) <= 215 or not 16 <= len(trash) <= 52:
        return None
    left, right = min(x for x, _ in label), max(x for x, _ in label)
    if not 50 <= right - left + 1 <= 62 or abs(left + right - 681) > 6:
        return None
    return tint, label, trash


def same_review(frame, installed):
    """Only the flat primary fill may change under the x86 tablet pointer."""
    before, after = open_controls(installed), open_controls(frame)
    if before is None or after is None or before[1:] != after[1:]:
        return False
    # The title, package and certificate must still identify the same card.
    for row in ((88, 137, 448, 188), (30, 295, 427, 362)):
        if fraction(frame, installed, row, 35) >= 0.005:
            return False
    if before[0] != after[0]:
        adjusted = bytearray(frame)
        for y in range(922, 969):
            for pos in range(3 * (480 * y + 219), 3 * (480 * y + 463), 3):
                if frame[pos:pos + 3] == after[0] and installed[pos:pos + 3] == before[0]:
                    adjusted[pos:pos + 3] = before[0]
        frame = adjusted
    return fraction(frame, installed, SHEET, 35) < 0.022


def tap_point(at):
    """Keep the pointer outside text, unless a step names a specific control."""
    if isinstance(at, tuple):
        return at
    return (340 if at == 944 else 405), at


def install(phone, read, wait, expected, *, arm, source, saved, digest,
            reopens=False, snapshot=None):
    """Review and install a pinned APK without starting its Activity."""
    def serial():
        return phone.log.read_text(errors="replace")

    require(hashlib.sha256(expected).hexdigest() == digest, f"unexpected signed APK at {source}")
    require(read(source) == expected, "different input APK")
    before = android["review"](phone, False)
    require(read(saved) is None, "installed before approval")
    audit(serial(), arm, ())
    if snapshot:
        snapshot("review")
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: fraction(f, before, SHEET, 35) > 0.022
                            and (not reopens or open_controls(f) is not None))
    require(read(saved) == read(source) == expected, "installed APK differs")
    audit(serial(), arm, ())
    if snapshot:
        snapshot("installed")
    return installed


def exercise(phone, read, wait, expected, *, arm, source, saved, digest, steps, visible, marker,
             snapshot=None, perform=None):
    def serial():
        return phone.log.read_text(errors="replace")

    reopens = sum(tap_point(at)[1] == 944 for _, at, *_ in steps) > 1
    installed = install(phone, read, wait, expected, arm=arm, source=source, saved=saved,
                        digest=digest, reopens=reopens, snapshot=snapshot)
    masks, history, sequence = {}, [], ()
    for name, point, screen, status, group in steps:
        x, y = tap_point(point)
        if y == 944 and history:
            # An explicit second Open starts a fresh Activity in this boot.
            tap(phone, 36, 90, 2)
            tap(phone, 155, 194, 2)
            phone.frame(name + "-review", lambda f: same_review(f, installed))
            require(read(saved) == read(source) == expected, "package changed on return")
            audit(serial(), arm, sequence)
        previous_count = len(sequence)
        sequence += group
        if perform is None:
            tap(phone, x, y, 2)
        else:
            perform(phone, name, x, y)

        def ready(frame):
            # A tap can leave the screen unchanged. Require its own
            # protected return before accepting a matching frame.
            return (len(events(serial(), arm)) >= len(sequence)
                    and (y != 944 or fraction(frame, installed, SHEET) > 0.07)
                    and visible(frame, screen, status, masks) is not None)

        frame = phone.frame(name, ready)
        records = audit(serial(), arm, sequence)
        require(read(saved) == read(source) == expected, "package changed while open")
        found = visible(frame, screen, status, masks)
        for label, mask in found.items():
            masks.setdefault(label, mask)
        history.append({"frame": name, "screen": screen, "status": status,
                        "status_pixels": len(found[status]), "events": [r[1:] for r in records[previous_count:]]})
        if snapshot:
            history[-1]["private_state"] = snapshot(name)
            audit(serial(), arm, sequence)
    report = {"target": "arm64" if arm else "x86_64", "apk_sha256": digest,
              "code_bytes": records[0][0], "event_count": len(records), "steps": history}
    (phone.out / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print(marker, report, flush=True)
