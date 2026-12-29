"""Check the single aggregate emitted for the first accepted application frame."""
import re
from statistics import median

TAG = "usb-index:"
LOAD = "desktop: load wayland "
WINDOW = "desktop: native window opened wayland "
ROLES = ("linker", "header", "whole", "mapping", "partial", "data")
FIELDS = ("requests", "bytes", "pages", "repeated", "from_header", "wait_ns")
PAGE = 4096
HEADER = 64 + 28 * 24
NUMBER = r"(0|[1-9][0-9]{0,19})"
ROW = re.compile(re.escape(TAG) + f" pid={NUMBER} sectors={NUMBER} promoted={NUMBER},{NUMBER}"
                 + "".join(" " + role + "=" + ",".join([NUMBER] * len(FIELDS)) for role in ROLES)
                 + r"\r?\n")


def unsigned(x, bits=32):
    return type(x) is int and 0 <= x < 1 << bits


def totals(row):
    def total(key):
        return sum(row[role][key] for role in ROLES)
    return dict(requests=total("requests"), logical_bytes=total("bytes"),
                verified_page_bytes=PAGE * total("pages"),
                unique_page_bytes=PAGE * (total("pages") - total("repeated")),
                repeated_page_bytes=PAGE * total("repeated"),
                first_reuse_after_header_bytes=PAGE * total("from_header"),
                metadata_sectors=row["sectors"] - PAGE // 512 * total("pages"),
                wait_ns=total("wait_ns"))


def check(row, pid, reads, client):
    """Validate both the guest line and each persisted sample before comparison."""
    if (type(row) is not dict or set(row) != {"pid", "sectors", "promoted", "promoted_bytes", *ROLES}
            or not unsigned(pid) or not pid or not unsigned(row["pid"]) or row["pid"] != pid
            or not unsigned(row["sectors"], 64) or not unsigned(reads, 64) or reads % 512
            or row["sectors"] * 512 + client["INDEX"][0] > reads
            or not unsigned(row["promoted"]) or not unsigned(row["promoted_bytes"])):
        raise ValueError("bad indexed archive owner, promotion or device totals")
    for role in ROLES:
        part = row[role]
        if (type(part) is not dict or set(part) != set(FIELDS)
                or any(not unsigned(part[k], 64 if k == "wait_ns" else 32) for k in FIELDS)):
            raise ValueError("invalid indexed archive counters")
        count, size, pages, repeated, first, wait = (part[k] for k in FIELDS)
        if (not first <= repeated <= pages or not count <= pages
                or not count <= size <= pages * PAGE or pages * PAGE - size > 2 * (PAGE - 1) * count
                or not count and wait):
            raise ValueError("invalid page overlap or inactive role")
    linker, header = row["linker"], row["header"]
    cost = totals(row)
    if (linker["requests"] != 1 or linker["repeated"] or header["from_header"]
            or header["bytes"] != HEADER * header["requests"] or header["pages"] > header["requests"] * 2
            or cost["first_reuse_after_header_bytes"] > (header["pages"] - header["repeated"]) * PAGE
            or cost["unique_page_bytes"] > client["SYSTEM"][0] or cost["metadata_sectors"] < 0
            or not 0 < cost["wait_ns"] < 1 << 64
            or bool(row["promoted"]) != bool(row["promoted_bytes"])
            or row["promoted"] > row["promoted_bytes"]
            or any(row[name] > sum(row[r][k] for r in ("whole", "header", "data"))
                   for name, k in (("promoted", "requests"), ("promoted_bytes", "bytes")))):
        raise ValueError("unmatched archive reads, reuse or device wait")
    return row


def read(before, running, pid, reads, client, *, expected):
    if TAG in before or not running.startswith(before) or running.count(TAG) != int(expected):
        raise ValueError("early, missing, unexpected or repeated indexed USB report")
    if not expected:
        return None
    lines = [line for line in running[len(before):].splitlines(keepends=True)
             if line.startswith((LOAD, TAG, WINDOW))]
    if (len(lines) != 3 or not lines[0].startswith(f"{LOAD}pid={pid} ")
            or not lines[-1].startswith(f"{WINDOW}pid={pid} ") or not (match := ROW.fullmatch(lines[1]))):
        raise ValueError("invalid indexed USB report or frame order")
    owner, sectors, count, size, *parts = map(int, match.groups())
    row = dict(pid=owner, sectors=sectors, promoted=count, promoted_bytes=size)
    for n, role in enumerate(ROLES):
        row[role] = dict(zip(FIELDS, parts[n * len(FIELDS):(n + 1) * len(FIELDS)], strict=True))
    return check(row, pid, reads, client)


def summary(samples):
    """Median of each individual total, never a sum of per-role medians."""
    if len(samples) != 3:
        raise ValueError("expected three indexed read reports")
    rows = list(map(totals, samples))
    values = {k: median(row[k] for row in rows) for k in rows[0]}
    for k in ("sectors", "promoted", "promoted_bytes"):
        values[k] = median(sample[k] for sample in samples)
    for role in ROLES:
        values[role] = {k: median(sample[role][k] for sample in samples) for k in FIELDS}
    return dict(samples=samples, totals=rows, median=values)
