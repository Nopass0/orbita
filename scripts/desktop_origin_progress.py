"""A bounded census of a stopped desktop turn. No paths, text or addresses."""
import desktop_failure as detail

WAIT = ("ready", "futex", "poll", "epoll", "read", "write", "child", "signal", "sleep", "other")
STATES = (*WAIT, "gone")
LIMIT = (1 << 32) - 1


def _values(text):
    return [detail.number(n, LIMIT) for n in text.split("/")]


def parse(value, calls):
    """The selected group can be a child. The histories always describe the original group."""
    if len(value) > 640:
        raise ValueError("oversized startup history")
    head, fields = value.split(" waits=")
    groups, peers, runnable = _values(head)
    if not groups or runnable > peers or groups == 1 and peers:
        raise ValueError("inconsistent startup population")
    result = dict(groups=groups, child_threads=peers, child_ready=runnable)
    if fields == "-":
        return dict(result, primary=None)
    body, marker, masks = fields.partition(" assets=")
    body, polled, counts_text = body.partition(" epolls=")
    waits, *rest = body.split(" ")
    state, deadline, *counts, timed = _values(waits)
    buckets = dict(zip(WAIT, counts, strict=True))
    possible = sum(buckets[k] for k in ("futex", "poll", "epoll", "signal", "sleep", "other"))
    if (state >= len(STATES) or deadline > 1 or state < len(WAIT) and not counts[state]
            or deadline and STATES[state] not in ("futex", "poll", "epoll", "signal", "sleep", "other")
            or deadline > timed or not buckets["sleep"] <= timed <= possible
            or STATES[state] == "sleep" and not deadline):
        raise ValueError("inconsistent primary waits")
    primary = dict(main=STATES[state], deadline=bool(deadline), waits=buckets, timed=timed)
    for field, token in zip(("seen", "leader", "recent", "errors", "files"), rest, strict=True):
        name, raw = token.split("=")
        if name != field:
            raise ValueError("unexpected primary field")
        primary[field] = detail.number(raw, LIMIT) if field in ("seen", "leader") else detail.rows(raw, field)
    if (not primary["leader"] <= primary["seen"] <= calls
            or len(primary["recent"]) > 6 or len(primary["errors"]) > 4 or len(primary["files"]) > 4):
        raise ValueError("inconsistent primary history")
    for rows in (primary["recent"], primary["errors"]):
        if any(role not in (1, 2) for role, *_ in rows):
            raise ValueError("non-primary startup history")
        if (sum(row[3] for row in rows) > primary["seen"]
                or sum(row[3] for row in rows if row[0] == 1) > primary["leader"]):
            raise ValueError("unbound primary call")
    if polled:
        checks, ready = map(detail.number, counts_text.split("/"))
        if not checks or ready > checks:
            raise ValueError("inconsistent epoll readiness")
        primary["poll_epoll"] = dict(checks=checks, ready=ready)
    if marker:
        primary["origin_assets"] = detail.origin_assets(masks, calls)
    return dict(result, primary=primary)
