"""Validate fixed, bounded, numeric records for a single failed GUI launch."""
import re

PREFIX = "usb-failure: "
COUNTERS = ("pid", "error", "calls", "unsupported", "children", "clients", "protocol", "commits",
            "opened", "used", "opens", "read", "mapped", "terminal")
NUMBER = re.compile(r"(?:0|[1-9][0-9]{0,19})")
MASK = (1 << 64) - 1


def number(text, maximum=MASK):
    if not NUMBER.fullmatch(text) or int(text) > maximum:
        raise ValueError("bad numeric field")
    return int(text)


def rows(value, name):
    if value == "-":
        return []
    groups = value.split(",")
    if len(groups) > (12 if name == "recent" else 8):
        raise ValueError("history overflow")
    result = []
    maxima = (7, 9, 10) if name == "files" else (4, 512, 255, 255)
    for group in groups:
        record = [number(item, limit) for item, limit in zip(group.split("/"), maxima, strict=True)]
        if record[0] == 0:
            raise ValueError("empty operation")
        if name != "files":
            error, count = record[-2:]
            if not count or 133 < error < 255 or (name == "errors" and not error):
                raise ValueError("inconsistent call record")
        result.append(record)
    return result


def parse(line, job):
    """Match the current job before its first window or exit. Never return log text."""
    if any(key in job for key in ("mount_ms", "exit", "failure")):
        raise ValueError("stale failure receipt")
    if len(line) > 896 or not line.startswith(PREFIX):
        raise ValueError("unknown failure receipt")
    receipt = {}
    tokens = line[len(PREFIX):].split(" ")
    for key, token in zip((*COUNTERS, "recent", "errors", "files"), tokens, strict=True):
        name, _, value = token.partition("=")
        if name != key:
            raise ValueError("unknown failure key")
        receipt[key] = number(value) if key in COUNTERS else rows(value, key)
    if receipt.pop("pid") != job.get("pid"):
        raise ValueError("unrelated owner")
    if (receipt["error"] > 1 or receipt["terminal"] not in (0, 2, 3, 4)
            or receipt["terminal"] and not receipt["error"]
            or receipt["unsupported"] > receipt["calls"]
            or not receipt["used"] <= receipt["opened"] <= min(32, receipt["opens"])
            or bool(receipt["used"]) != bool(receipt["read"] or receipt["mapped"])
            or bool(receipt["opens"]) != bool(receipt["opened"])):
        raise ValueError("inconsistent failure receipt")
    return receipt
