"""Bounded, numeric exit observations for the active original desktop program."""
import re

import desktop_failure as detail
import desktop_origin_progress
import desktop_origin_forks
import desktop_origin_probes

TAG = "usb-child-"
MODE_TAG = "usb-jitless:"


def _pattern(name, fields):
    return re.compile(TAG + name + ":" + "".join(
        rf" {key}=(?P<{key}>0|[1-9][0-9]{{0,9}})" for key in fields.split()))


EXIT = _pattern("exit", "pid seq exec kept code signal threads")
SUMMARY = _pattern("summary", "pid children threads overflow")


PROTECTION = detail.PROTECTION


LOADING = "usb-loading:"
START_FIELDS = ("pid", "turns", "calls", "timers", "unsupported", "children",
                "clients", "protocol", "commits", "read", "mapped")
DETAIL_FIELDS = START_FIELDS + ("phase", "free_bytes", "free_blocks", "used_frames")
TURN_COUNTS = (0, *(1 << i for i in range(13)))
DETAIL_TURNS = tuple(sorted((*TURN_COUNTS, *range(288, 512, 32))))
ORIGIN_TURNS = (*DETAIL_TURNS, 8192, 16384, 32768)


def _loading(fields):
    return re.compile(re.escape(LOADING) + "".join(
        rf" {key}=(0|[1-9][0-9]{{0,19}})" for key in fields))


START_ROW, DETAIL_ROW = map(_loading, (START_FIELDS, DETAIL_FIELDS))


def startup(line, job):
    """Accept a bounded prefix of pre-window samples for one mapped owner."""
    line, marker, activity = line.partition(" origin=")
    match = DETAIL_ROW.fullmatch(line) or START_ROW.fullmatch(line)
    if (not match or type(job.get("pid")) is not int or not 0 < job["pid"] < 1 << 32
            or "mapping_ms" not in job or any(k in job for k in ("exit", "mount_ms", "failure"))):
        raise ValueError("invalid startup sample or owner")
    detailed = match.re is DETAIL_ROW
    keys, turns = (DETAIL_FIELDS, DETAIL_TURNS) if detailed else (START_FIELDS, TURN_COUNTS)
    if marker:
        turns = ORIGIN_TURNS
    fields = dict(zip(keys, map(detail.number, match.groups()), strict=True))
    prior = job.get("startup", [])
    if (fields.pop("pid") != job["pid"] or len(prior) >= len(turns)
            or fields["turns"] != turns[len(prior)] or fields["unsupported"] > fields["calls"]
            or prior and (detailed != ("phase" in prior[-1])
                          or any(fields[k] < prior[-1][k] for k in START_FIELDS[1:]))):
        raise ValueError("inconsistent startup samples")
    if detailed:
        # Available memory can grow or shrink between turns. Every free
        # block contains two machine words and all blocks are word aligned.
        phase = fields["phase"]
        free, blocks = fields["free_bytes"], fields["free_blocks"]
        if (phase > 4 or (phase >= 2) != bool(fields["clients"])
                or (phase == 4) != bool(fields["commits"]) or prior and phase < prior[-1]["phase"]
                or bool(free) != bool(blocks) or free < 16*blocks or free % 8
                or fields["used_frames"] >= 1 << 52):
            raise ValueError("inconsistent startup phase or memory")
    if marker and not detailed or prior and bool(marker) != ("activity" in prior[-1]):
        raise ValueError("mixed startup formats")
    if marker:
        activity, observed, counters = activity.partition(" services=")
        current = fields["activity"] = desktop_origin_progress.parse(activity, fields["calls"])
        previous = prior[-1]["activity"] if prior else {}
        if prior and bool(observed) != ("services" in previous):
            raise ValueError("mixed startup service counters")
        if observed:
            current["services"] = desktop_origin_progress.services(counters, fields, previous)
        if prior and current["primary"] is not None and previous["primary"] is not None:
            desktop_origin_progress.advice_history(current["primary"], previous["primary"])
            desktop_origin_forks.history(current["primary"], previous["primary"])
            desktop_origin_probes.history(current["primary"], previous["primary"])
            if (("clock" in current) != ("clock" in previous) or "clock" in current
                    and current["clock"]["elapsed_ms"] < previous["clock"]["elapsed_ms"]):
                raise ValueError("inconsistent startup clock")
            desktop_origin_progress.check_resumes(current["primary"], previous["primary"])
    job.setdefault("startup", []).append(fields)


def jitless(before, after, job, requested):
    """Confirm what the launcher passed, without assuming which flags the browser honored."""
    tag = MODE_TAG
    if tag in before or not after.startswith(before) or type(requested) is not bool:
        raise ValueError("invalid browser mode session")
    lines = [line for line in after[len(before):].splitlines(keepends=True) if tag in line]
    # start_mounted emits the flag after queueing, before the first window.
    # Without a job there is no process to which a request could be attributed.
    if job == {} and not lines:
        return None
    queued = type(job.get("mapping_ms")) is int and 0 <= job["mapping_ms"] < 1 << 64
    if (type(job.get("pid")) is not int or not 0 < job["pid"] < 1 << 32
            or not queued and "mount_ms" not in job):
        raise ValueError("invalid browser mode owner")
    if requested:
        expected = f"{tag} pid={job['pid']}"
        if len(lines) != 1 or lines[0] not in (expected+"\n", expected+"\r\n"):
            raise ValueError("missing or inconsistent browser comparison mode")
    elif lines:
        raise ValueError("unexpected browser comparison mode")
    return requested


def widget(before, after, job, requested, *, file_reads=False, file_maps=False):
    """Verify a single payload receipt. Absence does not imply a module load."""
    tag = "usb-widget:"
    if (tag in before or not after.startswith(before) or type(requested) is not bool
            or type(file_reads) is not bool or file_reads and not requested
            or type(file_maps) is not bool or file_maps and not file_reads):
        raise ValueError("invalid browser module session")
    rows = [line for line in after[len(before):].splitlines(keepends=True) if tag in line]
    if not rows:
        return None
    if (not requested or len(rows) != 1 or "mount_ms" not in job
            or type(job.get("pid")) is not int or not 0 < job["pid"] < 1 << 32):
        raise ValueError("unknown browser module owner")
    for result in (0, 1):
        expected = f"{tag} pid={job['pid']} verified={result}"
        if file_reads:
            expected += " file_reads=1"
        if file_maps:
            expected += " file_maps=1"
        if rows[0] in (expected+"\n", expected+"\r\n"):
            return bool(result)
    raise ValueError("bad browser module receipt")


def widget_maps(before, after, job, requested, verified):
    """Decode completed mmap results only for an already stopped, matching owner."""
    tag = "usb-widget-map:"
    if tag in before or not after.startswith(before) or type(requested) is not bool:
        raise ValueError("invalid browser map session")
    data = after[len(before):]
    lines = [line for line in data.splitlines(keepends=True) if tag in line]
    if not lines:
        # An older kernel without this probe supplies no information.
        return None
    pid = job.get("pid")
    if (not requested or len(lines) != 1 or type(pid) is not int or not 0 < pid < 1 << 32
            or "mount_ms" not in job or "window_stop" not in job
            or job["window_stop"].get("error") != 1 or job.get("exit") != 139):
        raise ValueError("missing stopped browser map owner")
    stop = f"usb-window-stop: pid={pid} "
    exit_line = "desktop job wayland exit=139 "
    if (data.count(stop) != 1 or data.count(exit_line) != 1
            or not data.index(stop) < data.index(tag) < data.index(exit_line)):
        raise ValueError("browser map record outside the stop")
    row = re.fullmatch(rf"{tag} pid={pid} primary=([0-9/]+) children=([0-9/]+)"
                       r"(?: reads=([0-9/]+))?\r?\n", lines[0])
    if not row or len(lines[0]) > 96:
        raise ValueError("invalid browser map record")
    modes = ("read", "write", "execute", "other")
    errors = ("access", "memory", "invalid", "io", "other")

    def names(number, labels):
        return [label for i, label in enumerate(labels) if number & (1 << i)]

    def section(text):
        ok, denied, reasons = [detail.number(t, n) for t, n in
                               zip(text.split("/"), (31, 15, 31), strict=True)]
        if (ok and verified is not True or ok & 16 and not ok & 4
                or bool(denied) != bool(reasons)):
            raise ValueError("inconsistent browser map modes")
        return dict(installed=names(ok, modes), denied=names(denied, modes),
                    errors=names(reasons, errors), executable_span=bool(ok & 16))

    def reads(text):
        mask = detail.number(text, 255)
        # A nonempty transfer belongs to one start class. The body
        # and trailer bits record intersection with those file regions.
        if (mask and verified is not True or mask & (4 | 16) and not mask & 64
                or mask & 64 and not mask & (4 | 8 | 16 | 32)
                or mask & 128 and not mask & (16 | 32)):
            raise ValueError("inconsistent browser read classes")
        return names(mask, ("prefix_short", "prefix_64", "prefix_736", "prefix_other",
                            "prefix_page_or_more", "nonzero_offset", "body", "trailer"))

    result = dict(primary=section(row[1]), children=section(row[2]))
    if row[3] is not None:
        normal, positioned, child_normal, child_positioned = map(reads, row[3].split("/"))
        result["primary"]["reads"] = dict(stream=normal, positioned=positioned)
        result["children"]["reads"] = dict(stream=child_normal, positioned=child_positioned)
    return result


def _fault(line, job):
    """A presented window has already connected and committed a buffer."""
    parts = line.split(" ")
    if (len(line) > 640 or len(parts) not in (7, 8, 10, 11) or parts[0] != "usb-child-fault:"
            or type(job.get("pid")) is not int or not 0 < job["pid"] < 1 << 32
            or "mount_ms" not in job or parts[1] != f"pid={job['pid']}"
            or not parts[2].startswith("fault=")):
        raise ValueError("invalid first child fault")
    fault = detail.event(parts[2][6:], "child_fault", {"clients": True, "commits": True}, details=True)
    if not fault:
        raise ValueError("missing first child fault")
    detail.child_rows(parts[3:5], fault)
    if len(parts) in (8, 11):
        code = parts.pop(5)
        if not re.fullmatch(r"cp=[0-5]", code):
            raise ValueError("bad memory protection code")
        why = PROTECTION[int(code[-1])]
        if why is not None:
            matching = [i for i, row in enumerate(fault["errors"]) if row[1:3] == [10, 13]]
            if not matching:
                raise ValueError("missing child mprotect error")
            fault["protection"] = {"error_index": matching[-1], "reason": why}
    detail.add_child("usb-child: " + " ".join([parts[1], *parts[5:]]),
                     {"pid": job["pid"], "failure": {"child_fault": fault}})
    return fault


def read(before, after, job):
    """Return only counters for this owner. Absence is not a zero-exit assertion."""
    if not after.startswith(before) or TAG in before:
        raise ValueError("stale desktop exit history")
    exits, summaries = [], []
    fault = None
    total = threads = 0
    for line in after[len(before):].splitlines(keepends=True):
        if TAG not in line:
            continue
        if not line.endswith("\n"):
            raise ValueError("incomplete child receipt")
        row = line.removesuffix("\n").removesuffix("\r")
        if row.startswith("usb-child-fault:"):
            if (fault is not None or not exits
                    or len(exits) < 32 and not any(item["signal"] == 11 for item in exits)):
                raise ValueError("unmatched child fault")
            fault = _fault(row, job)
            continue
        match = EXIT.fullmatch(row) or SUMMARY.fullmatch(row)
        if not match:
            raise ValueError("malformed child receipt")
        data = {key: int(raw) for key, raw in match.groupdict().items()}
        if (max(data.values()) >= 1 << 32 or data["pid"] == 0
                or type(job.get("pid")) is not int or data["pid"] != job["pid"]
                or "mount_ms" not in job or data["threads"] < threads):
            raise ValueError("invalid desktop owner or decreasing thread count")
        threads = data["threads"]
        if match.re is EXIT:
            if (len(exits) >= 32 or data["seq"] != len(exits)+1
                    or data["exec"] > 1 or data["kept"] > 1 or data["code"] > 255
                    or data["signal"] > 64 or data["signal"] and data["code"]):
                raise ValueError("inconsistent child exit")
            exits.append(data)
        else:
            count = data["children"]
            if (len(summaries) >= 16 or count < total or min(32, count) != len(exits)
                    or data["overflow"] != int(count > 32)
                    or summaries and data == summaries[-1]):
                raise ValueError("inconsistent child summary")
            summaries.append(data)
            total = count
    if not (exits or summaries):
        return None
    # Individual rows are immediate. A summary is rate limited, so the
    # newest rows may be newer than the last reported total.
    data = {"exits": exits, "summaries": summaries}
    if fault is not None:
        data["first_fault"] = fault
    return data
