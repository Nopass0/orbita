"""Validate fixed, bounded, numeric records for a single failed GUI launch."""
import re

PREFIX = "usb-failure: "
COUNTERS = ("pid", "error", "calls", "unsupported", "children", "clients", "protocol", "commits",
            "opened", "used", "opens", "read", "mapped", "terminal")
NUMBER = re.compile(r"(?:0|[1-9][0-9]{0,19})")
MASK = (1 << 64) - 1
EVENTS = ("missing", "child_fault", "main_fault")
ROLES = (None, "primary_main", "primary_worker", "child_main", "child_worker")
PHASES = (None, "before_client", "connected", "configured", "committed")
KINDS = (None, "invalid_opcode", "general_protection_idt3", "general_protection",
         "page_missing", "page_protection", "other_exception", "page_denied", "unclassified_kill")
VECTORS = (None, 6, 13, 13, 14, 14, None, None, None)
ACCESS = (None, "read", "write", "execute")
ZONE = {0: None, 1: "low_page", 5: "other"}
LEVELS = (None, "Fatal", "Error", "Warning", "Info")
DOMAINS = (None, "Process", "Thread", "Sandbox", "Dbus", "Ipc", "Memory", "Files", "Graphics",
           "Renderer", "Network", "V8", "Wayland", "Base", "Browser", "Component", "Media",
           "Service", "Ui", "Other")
REASONS = (None, "Missing", "Gone", "NotDirectory", "Denied", "Forbidden", "Invalid", "Descriptor",
           "FileLimit", "Storage", "Allocation", "Unsupported", "Refused", "Reset", "Pipe",
           "Retry", "Connect", "Timeout", "Check", "Other")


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


def event(value, name, receipt):
    """A bounded numeric code indexes a local vocabulary. No client strings."""
    if value == "-":
        return None
    parts = value.split("/")
    if name == "missing":
        role, syscall, phase = [number(v, n) for v, n in zip(parts, (4, 512, 4), strict=True)]
    else:
        limits = (4, 4, 8, 3, 5, 5, 4, 19, 19)
        role, phase, kind, access, target, stack, level, domain, reason = [
            number(v, n) for v, n in zip(parts, limits, strict=True)
        ]
    if (not role or phase >= 2 and not receipt["clients"]
            or phase == 4 and not receipt["commits"]):
        raise ValueError("unconfirmed failure role or display phase")
    result = dict(role=ROLES[role], phase=PHASES[phase])
    if name == "missing":
        return dict(result, number=syscall if syscall < 512 else None)
    if ((name == "child_fault") != (role >= 3)
            or name == "main_fault" and role + 1 != receipt["terminal"]
            or not kind or target not in ZONE or stack not in ZONE
            or not bool(level) == bool(domain) == bool(reason)):
        raise ValueError("invalid failure domain, owner or exception class")
    if kind in (4, 5):
        valid = access and target and stack
    elif kind == 7:
        valid = not (target or stack)
    elif kind == 8:
        valid = not (access or target or stack)
    else:
        valid = stack and not (access or target)
    if not valid:
        raise ValueError("inconsistent hardware exception")
    result.update(kind=KINDS[kind], vector=VECTORS[kind], access=ACCESS[access],
                  target=ZONE[target], stack=ZONE[stack])
    if level:
        result["last_stderr"] = dict(level=LEVELS[level], domain=DOMAINS[domain], reason=REASONS[reason])
    return result


def parse(line, job):
    """Match the current job before its first window or exit. Never return log text."""
    if any(key in job for key in ("mount_ms", "exit", "failure")):
        raise ValueError("stale failure receipt")
    if len(line) > 896 or not line.startswith(PREFIX):
        raise ValueError("unknown failure receipt")
    receipt = {}
    tokens = line[len(PREFIX):].split(" ")
    fields = (*COUNTERS, "recent", "errors", "files")
    # Older kernels end after files. A new receipt is accepted only with
    # all three fields in order, including explicit absence markers.
    for key, token in zip(fields, tokens[:len(fields)], strict=True):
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
    if len(tokens) > len(fields):
        for key, token in zip(EVENTS, tokens[len(fields):], strict=True):
            name, _, value = token.partition("=")
            if name != key:
                raise ValueError("unknown failure detail")
            receipt[key] = event(value, key, receipt)
        if (bool(receipt["missing"]) != bool(receipt["unsupported"])
                or bool(receipt["main_fault"]) != (receipt["terminal"] in (2, 3))
                or receipt["children"] and not receipt["child_fault"]
                or receipt["child_fault"] and not (receipt["children"] or
                      receipt["error"] and receipt["terminal"] in (0, 4))):
            raise ValueError("inconsistent first failure details")
    return receipt
