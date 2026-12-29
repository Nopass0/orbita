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
