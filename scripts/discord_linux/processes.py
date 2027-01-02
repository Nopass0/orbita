"""Aggregate, fixed-category process checks in the disposable Linux file comparison."""
import ctypes
import os
from pathlib import Path
import re


ROOT = Path("/run/core-check/events")
TARGETS = {
    "owner": ("/opt/Discord/Discord",),
    "self_link": ("/proc/self/exe",),
    "reporter": ("/opt/Discord/chrome_crashpad_handler",),
    "relative_reporter": ("chrome_crashpad_handler", "./chrome_crashpad_handler"),
    "sandbox": ("/opt/Discord/chrome-sandbox",),
}
# Only these exact names in the fresh, disposable profile or the stock
# application tree. Do not enumerate the directory or retain its contents.
PROFILE = "/home/.config/discord/"
PROFILE_FILES = {
    "settings": PROFILE + "settings.json",
    "state": PROFILE + "Local State",
    "logs": PROFILE + "logs",
    "preferences": PROFILE + "Preferences",
    "version": PROFILE + "1.0.177",
    "modules": PROFILE + "1.0.177/modules",
    "resource_modules": "/opt/Discord/resources/modules",
    "blackbox": PROFILE + "blackbox.json",
    "dumps": PROFILE + "Crash Reports",
    "crashpad": PROFILE + "Crashpad",
    "cache": PROFILE + "Cache",
}
PROFILE_CALLS = ("openat", "statx")
# These three syscall groups are armed only for the original thread.
# No argument other than the protocol constants is inspected. In
# particular, never inspect the recipient, peer, descriptor or option data.
IPC = {
    "socket": ("syscalls/sys_enter_socket", ("netlink", "route")),
    "pair": ("syscalls/sys_enter_socketpair", ("seqpacket",)),
    "cred": ("syscalls/sys_enter_setsockopt", ("passcred",)),
}
PRIMARY = ("leader", *IPC)
EVENTS = {
    **IPC,
    "requested": ("syscalls/sys_enter_execve", tuple(TARGETS)),
    "loaded": ("sched/sched_process_exec", tuple(TARGETS)),
    "signals": ("syscalls/sys_enter_rt_sigaction", ("kill", "stop", "invalid")),
    **{call: ("syscalls/sys_enter_" + call, tuple(PROFILE_FILES)) for call in PROFILE_CALLS},
    "leader": ("task/task_newtask", ("tasks", "threads", "vfork")),
}
STATES = ("unavailable", "unsupported", "probe_failed", "setup_failed", "observed", "invalid")
FILES = ("app_archive", "build_info", "crash_reporter")
PROBE = "/usr/bin/true"


def rule(group, label, leader=None):
    # Fixed equality tests only. A task ID is used solely as a kernel
    # predicate for the primary thread, never as a key or a receipt field.
    if label != "probe" and label not in EVENTS[group][1]:
        raise ValueError("unknown observation")
    if group in ("requested", "loaded"):
        field = "filename.ustring" if group == "requested" else "filename"
        names = (PROBE,) if label == "probe" else TARGETS[label]
        condition = " || ".join(f'{field} == "{name}"' for name in names)
    elif group in PROFILE_CALLS:
        # Calibrate against the same owner file as the module checks.
        # Exclude PID 1 and all of its own profile existence checks.
        if label == "probe":
            condition = 'common_pid == 1 && filename.ustring == "/opt/Discord/resources/build_info.json"'
        else:
            condition = f'common_pid != 1 && filename.ustring == "{PROFILE_FILES[label]}"'
    elif group == "signals":
        if label == "probe":
            condition = "common_pid == 1 && sig == 10 && act == 0"
        elif label == "invalid":
            condition = "common_pid != 1 && (sig < 1 || sig > 64)"
        else:
            condition = f"common_pid != 1 && act != 0 && sig == {9 if label == 'kill' else 19}"
    elif group in IPC:
        if label != "probe" and (type(leader) is not int or leader <= 1):
            raise ValueError("missing primary task")
        condition = "common_pid == 1" if label == "probe" else f"common_pid == {leader}"
        if group == "socket":
            # Calibrate only with a local datagram socket in the guest.
            if label == "probe":
                condition += " && family == 1 && (type == 2 || type == 524290)"
            else:
                condition += " && family == 16"
                if label == "route":
                    condition += " && protocol == 0"
        elif group == "pair":
            # SOCK_SEQPACKET alone or with SOCK_NONBLOCK and/or SOCK_CLOEXEC.
            condition += " && family == 1 && (type == 5 || type == 2053 || type == 524293 || type == 526341)"
        else:
            condition += " && level == 1 && optname == 16"
    elif label == "probe":
        condition = "common_pid == 1"
    else:
        if type(leader) is not int or leader <= 1:
            raise ValueError("missing primary task")
        condition = f"common_pid == {leader}"
        if label != "tasks":
            condition += f" && (clone_flags & {65536 if label == 'threads' else 16384})"
    return f"hist:keys=common_type:size=128:name=orb_run_{group}_{label} if ({condition})\n"


def counts(group, text):
    found = {}
    for section in text.split("# trigger info:")[1:]:
        label = re.findall(rf"\bname=orb_run_{group}_([a-z_]+)\b", section.splitlines()[0])
        values = re.findall(r"(?m)^\s*Hits:\s*([0-9]+)\s*$", section)
        dropped = re.findall(r"(?m)^\s*Dropped:\s*([0-9]+)\s*$", section)
        if (len(label) != 1 or label[0] in found or label[0] not in ("probe", *EVENTS[group][1])
                or len(values) != 1 or dropped != ["0"]):
            raise ValueError("invalid process observation")
        found[label[0]] = min(65535, int(values[0]))
    return found


def add(group, label, leader=None):
    with (ROOT / EVENTS[group][0] / "trigger").open("a") as target:
        target.write(rule(group, label, leader))


def read(group):
    return counts(group, (ROOT / EVENTS[group][0] / "hist").read_text())


class Observer:
    """Only PID 1 in the isolated RAM guest may install count-only triggers."""

    def __init__(self, run_probe, calibrate=None):
        self.points = {}
        self.status = dict.fromkeys(EVENTS, "unavailable")
        if os.getpid() != 1 or os.getuid() != 0:
            return
        for group, (relative, _) in EVENTS.items():
            if not (ROOT / relative / "hist").is_file():
                continue
            try:
                add(group, "probe")
                self.status[group] = "probe_failed"
            except (ValueError, OSError):
                self.status[group] = "unsupported"
        if "probe_failed" not in self.status.values():
            return
        # Query a disposition without changing it. The separate unprivileged
        # true process exercises creation and both execution counters.
        if ctypes.CDLL(None).syscall(13, 10, 0, 0, 8) != 0 or not run_probe(PROBE):
            return
        for group, state in self.status.items():
            if state == "probe_failed":
                try:
                    if group in (*PROFILE_CALLS, *IPC) and (calibrate is None or not calibrate(group)):
                        continue
                    if read(group) == {"probe": 1}:
                        self.status[group] = "setup_failed"
                        if group not in PRIMARY:
                            self.arm(group)
                except (ValueError, OSError):
                    pass

    def arm(self, group, leader=None):
        if self.status[group] != "setup_failed":
            return
        try:
            for label in EVENTS[group][1]:
                add(group, label, leader)
            self.status[group] = "observed"
        except (ValueError, OSError):
            pass

    def sample(self, stage, elapsed):
        if stage in self.points:
            return
        before = elapsed()
        values = {}
        for group, (_, labels) in EVENTS.items():
            if self.status[group] != "observed":
                continue
            try:
                row = read(group)
                if not row.pop("probe", 0) or row.keys() != set(labels):
                    raise ValueError("missing process observations")
                values[group] = [row[key] for key in labels]
            except (ValueError, OSError):
                self.status[group] = "invalid"
        self.points[stage] = (before, elapsed(), values)

    def result(self):
        # Drop a whole series if even one sample was unavailable.
        rows = {stage: [start, stop, {k: v for k, v in values.items() if self.status[k] == "observed"}]
                for stage, (start, stop, values) in self.points.items()}
        return dict(status=self.status, samples=rows)
