"""Check test-kit guest evidence for native application events or review only.

Use alongside the UI tests. A service count by itself does not establish
that the intended content appeared or that permission was obtained.
"""
import argparse
from pathlib import Path
import re

PREFIX = "native: Android ring3"
ENTRY = re.compile(re.escape(PREFIX) + r" pid=(\d+) code=(\d+) calls=(\d+) steps=(\d+) elapsed_ms=(\d+)")


def check_preview(log):
    """A read-only metadata card must not request the executable APK path."""
    if log.count("UEFI entry reached") != 1 or any(
            marker in log for marker in ("PANIC:", "Exception Type", "panicked at")):
        raise ValueError("abnormal preview boot")
    if "android offloaded to AP worker" in log or PREFIX in log:
        raise ValueError("preview started application validation or execution")


def check(log, *, review_only=False, require_compute=True):
    """Reject partial records and inconsistent per-event CPU accounting."""
    if log.count("UEFI entry reached") != 1 or "android offloaded to AP worker" not in log:
        raise ValueError("expected one boot and a package review on an AP")
    if any(w in log for w in ("PANIC:", "Exception Type", "panicked at")):
        raise ValueError("abnormal boot")
    seen = set()
    calls = steps = elapsed = 0
    for line in log.splitlines():
        if PREFIX not in line:
            continue
        record = ENTRY.fullmatch(line[line.index(PREFIX):].rstrip())
        if not record:
            raise ValueError("malformed ring 3 result")
        pid, size, requests, cost, ms = map(int, record.groups())
        if not (0 < pid < 2**32 and pid not in seen and 18 < size <= 4 * 1024**2
                and 0 < requests <= cost <= 4096):
            raise ValueError("invalid native execution accounting")
        seen.add(pid)
        calls += requests
        steps += cost
        elapsed += ms
    if review_only:
        if seen:
            raise ValueError("review or installation ran application code")
    elif not seen or (require_compute and steps <= calls):
        raise ValueError("missing native execution or computation")
    return len(seen), calls, steps - calls, elapsed


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("log", type=Path, help="serial.log or reboot.log")
    group = cli.add_mutually_exclusive_group()
    group.add_argument("--preview-only", action="store_true", help="forbid DEX preparation and application events")
    group.add_argument("--review-only", action="store_true", help="require zero application events")
    group.add_argument("--services-only", action="store_true", help="allow a method with no scalar operations")
    args = cli.parse_args()
    try:
        log = args.log.read_text(errors="replace")
        if args.preview_only:
            check_preview(log)
            print("ANDROID_PREVIEW_ONLY_PASS")
            raise SystemExit(0)
        values = check(log, review_only=args.review_only, require_compute=not args.services_only)
    except ValueError as exc:
        cli.error(str(exc))
    print("ANDROID_NATIVE_PASS events=%d services=%d compute=%d elapsed_ms=%d" % values)
