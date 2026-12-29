"""Validate the first desktop window's cold fork and CPU counters.

The caller launches one offline client on a clean BSP. Accept numeric fields
from the fixed diagnostic records only. Never export guest text or addresses.
"""
import re


def counters(log, name, fields):
    marker = f"linux: Wayland {name} first "
    names = fields.split()
    rule = re.escape(marker) + " ".join(key + r"=(\d+)" for key in names)
    matches = re.findall("^" + rule + "$", log, re.M)
    if len(matches) != 1 or log.count(marker) != 1:
        raise ValueError(f"need one complete {name} record")
    return dict(zip(names, map(int, matches[0]), strict=True))


def fork_activity(log, policy):
    if not policy:
        if "linux: Wayland fork memory first " in log or "linux: Wayland cow first " in log:
            raise ValueError("unrequested fork profile")
        return {}
    if policy not in ("copy", "cow"):
        raise ValueError("unknown fork policy")
    layout = counters(log, "fork memory", "cow attempts completed us reserved zero direct "
                      "cow_request copy_lendable copy_then_alias copy_other_rw copy_other")
    duration = counters(log, "entry ns", "leader_user leader_system workers_user workers_system "
                        "children_user children_system")
    sample = counters(log, "timer samples", "client linker libc qt text wayland other")
    timers = re.findall(r"^linux: Wayland first elapsed_ms=\d+ calls=\d+ timers=(\d+) ", log, re.M)
    if (layout["cow"] != int(policy == "cow")
            or layout["attempts"] != 1 or layout["completed"] != 1
            or not duration["leader_user"] or not layout["us"]
            or len(timers) != 1 or not sum(sample.values()) or sum(sample.values()) != int(timers[0])):
        raise ValueError("inconsistent cold fork or first-frame timer accounting")
    result = dict(fork=layout, entry_ns=duration, timer_samples=sample)
    if policy == "copy":
        if layout["cow_request"] or not layout["copy_lendable"] or "linux: Wayland cow first " in log:
            raise ValueError("unexpected sharing in the copy trial")
    else:
        cow = counters(log, "cow", "pages user_copy user_promote kernel_copy kernel_promote")
        if (not cow["pages"] or cow["pages"] != layout["cow_request"] or layout["copy_lendable"]
                or cow["user_copy"] + cow["kernel_copy"] > cow["pages"]):
            raise ValueError("private fork was not backed by the requested shared pages")
        result["cow"] = cow
    return result


RESPONSE = "linux: Wayland response"


def response_ready(log):
    """Wait for the entire record, including its serial newline."""
    return re.search("^" + re.escape(RESPONSE) + r" [^\n]*\n", log, re.M) is not None


def response_activity(log, expected):
    """A same-surface post-read interval can include background animation."""
    if not expected:
        if RESPONSE in log:
            raise ValueError("unrequested response profile")
        return {}
    click = "linux: Wayland view updated after pointer input"
    marker = RESPONSE + " first "
    fields = ("at_press at_release first_commit accepted_commit "
              "release_read_ns release_commit_ns release_accepted_ns possible_animation")
    sample = counters(log, "response", fields)
    canonical = marker + " ".join(f"{k}={n}" for k, n in sample.items())
    if (log.count(RESPONSE) != 1 or canonical not in log.splitlines()
            or log.count(click) != 1 or click not in log.splitlines()
            or not 0 <= log.find("source-window: frame_us=")
            < log.find("desktop: native window opened wayland ") < log.find(click) < log.find(marker)
            or not re.search(r"^linux: Wayland first [^\n]* releases=0 ", log, re.M)
            or sample["possible_animation"] != 1
            or not 0 < sample["at_press"] <= sample["at_release"]
            < sample["first_commit"] <= sample["accepted_commit"] < 2**64
            or not 0 < sample["release_read_ns"] <= sample["release_commit_ns"]
            <= sample["release_accepted_ns"] < 2**64):
        raise ValueError("inconsistent pointer response")
    sample["read_commit_ns"] = sample["release_commit_ns"] - sample["release_read_ns"]
    sample["commit_accepted_ns"] = sample["release_accepted_ns"] - sample["release_commit_ns"]
    return dict(response=sample)


ARCHIVE_IO = "desktop-archive-io:"


def archive_transfers(log, policy, frame, archive):
    """Bind actual completed AHCI submissions to the first-frame archive count."""
    if policy is None:
        if ARCHIVE_IO in log:
            raise ValueError("unrequested archive I/O sample")
        return {}
    if policy not in ("plain", "batch") or archive is None:
        raise ValueError("archive I/O requires the frozen indexed medium")
    fields = ("time_us batch metadata_commands metadata_sectors commands sectors "
              "reads bytes extents large_commands large_sectors errors").split()
    pattern = re.escape(ARCHIVE_IO) + " first " + " ".join(k + r"=(0|[1-9][0-9]{0,19})" for k in fields)
    rows = re.findall("^" + pattern + "$", log, re.M)
    if len(rows) != 1 or log.count(ARCHIVE_IO) != 1:
        raise ValueError("need one archive I/O sample")
    data = dict(zip(fields, map(int, rows[0]), strict=True))
    large, bulk = data["large_commands"], data["large_sectors"]
    small, rest = data["commands"] - large, data["sectors"] - bulk
    if (not 0 <= log.find("desktop-archive: stage=first ") < log.find(ARCHIVE_IO)
            < log.find("linux: Wayland view presented ") or data["time_us"] != frame
            or data["errors"] or not 0 < data["extents"] <= 2**32 or data["batch"] != int(policy == "batch")
            or data["sectors"] + data["metadata_sectors"] != archive["first"]["sectors"]
            or not 0 < data["metadata_commands"] <= data["metadata_sectors"] <= 128 * data["metadata_commands"]
            or not large < data["reads"] <= data["commands"] or not 0 < small <= rest <= 128 * small
            or data["bytes"] != 512 * data["sectors"] or data["sectors"] % 8
            or bool(large) != bool(data["batch"]) or bulk % 8
            or not 136 * large <= bulk <= 512 * large):
        raise ValueError("inconsistent archive transfers")
    return dict(archive_io=data)
