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


def glyphs(frame, y):
    """Remove row tint and vertical position before comparing glyphs."""
    points = set()
    for row in range(y - 17, y + 21):
        offset = 3 * (480 * row + 86) + 1
        paper = frame[offset]
        for x, sample in enumerate(frame[offset:offset + 3 * 308:3], 86):
            if abs(sample - paper) > 62:
                points.add((x, row))
    if len(points) < 120:
        return None
    left = min(x for x, _ in points)
    right = max(x for x, _ in points)
    if abs(left + right - 479) > 16:
        return None
    top = min(row for _, row in points)
    return right - left + 1, {(x, row - top) for x, row in points}


def visible(frame, screen, status, previous, *, rows, widths):
    """Require every expected label and reuse its first observed mask."""
    y, buttons = rows[screen]
    found = {}
    for i, label in enumerate((status,) + buttons):
        value = glyphs(frame, y if i == 0 else y + 54 + 62 * (i - 1))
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


def exercise(phone, read, wait, expected, *, arm, source, saved, digest, steps, visible, marker,
             snapshot=None):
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
    installed = phone.frame("installed", lambda f: fraction(f, before, SHEET, 35) > 0.022)
    require(read(saved) == read(source) == expected, "installed APK differs")
    audit(serial(), arm, ())
    if snapshot:
        snapshot("installed")

    masks, history, sequence = {}, [], ()
    for name, y, screen, status, group in steps:
        if y == 944 and history:
            # An explicit second Open starts a fresh Activity in this boot.
            tap(phone, 36, 90, 2)
            tap(phone, 155, 194, 2)
            phone.frame(name + "-review", lambda f: fraction(f, installed, SHEET, 35) < 0.022)
            require(read(saved) == read(source) == expected, "package changed on return")
            audit(serial(), arm, sequence)
        sequence += group
        # Keep the pointer outside the text windows.
        tap(phone, 340 if y == 944 else 405, y, 2)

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
                        "status_pixels": len(found[status]), "events": [r[1:] for r in records[-len(group):]]})
        if snapshot:
            history[-1]["private_state"] = snapshot(name)
            audit(serial(), arm, sequence)
    report = {"target": "arm64" if arm else "x86_64", "apk_sha256": digest,
              "code_bytes": records[0][0], "event_count": len(records), "steps": history}
    (phone.out / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print(marker, report, flush=True)
