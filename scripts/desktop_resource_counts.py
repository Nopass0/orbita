"""First-frame counts of data supplied to the selected executable family."""
import re

TAG = "usb-resource:"
KEYS = ("pid", "opened", "used", "opens", "read", "mapped", "first", "first_bytes",
        "repeat", "repeat_bytes", "partial", "partial_bytes", "first_io", "repeat_io")
ROW = re.compile(re.escape(TAG) + "".join(rf" {key}=(0|[1-9][0-9]{{0,19}})" for key in KEYS))


def parse(before, after, job, *, retained=False):
    """Accept one complete row. File names and serial output never leave the guest test."""
    if not after.startswith(before) or TAG in before:
        raise ValueError("stale resource counts")
    rows = [line for line in after[len(before):].splitlines(keepends=True) if TAG in line]
    if not rows:
        return None
    if len(rows) != 1 or not rows[0].endswith("\n"):
        raise ValueError("incomplete or repeated resource counts")
    match = ROW.fullmatch(rows[0].removesuffix("\n").removesuffix("\r"))
    if not match:
        raise ValueError("unexpected resource fields")
    r = dict(zip(KEYS, map(int, match.groups()), strict=True))
    return validate(r, job, retained=retained)


def validate(r, job, *, retained=False):
    if (type(r) is not dict or set(r) != set(KEYS)
            or any(type(n) is not int or not 0 <= n < 1 << 64 for n in r.values())
            or type(job.get("pid")) is not int
            or not 0 < r["pid"] < 1 << 32 or r["pid"] != job["pid"] or "mount_ms" not in job
            or not r["first"] <= r["used"] <= r["opened"] <= 32 or r["opened"] > r["opens"]
            or bool(r["opens"]) != bool(r["opened"])
            or bool(r["read"] or r["mapped"]) != bool(r["used"])):
        raise ValueError("inconsistent resource owner or access counts")
    if (r["mapped"] != r["first_bytes"] + r["repeat_bytes"] + r["partial_bytes"]
            or r["first_bytes"] > 96 << 20 or r["repeat"] and not r["first"]):
        raise ValueError("inconsistent mapped bytes")
    for kind in ("first", "repeat", "partial"):
        count, size = r[kind], r[kind+"_bytes"]
        if not count <= size <= count * (32 << 20):
            raise ValueError("invalid range count")
        # The first page of each file is retained on open. Neither the
        # header nor the padding up to a physical sector counts as body I/O.
        if retained and kind == "repeat":
            if r["repeat_io"] != 0:
                raise ValueError("repeated whole mapping read the source again")
        elif kind != "partial" and not max(size-count*4096, 0) <= r[kind+"_io"] <= size:
            raise ValueError("invalid mapped body size")
    return r
