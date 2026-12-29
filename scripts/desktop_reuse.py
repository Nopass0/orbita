"""Cold measurements for a pinned browser family on one write-protected USB.

No profile, program or page is prepared for another boot. The first two
matching dialog frames terminate a trial without a click on either option.
"""
from pathlib import Path
import re

import desktop_browser
import desktop_release as release
import desktop_usb_index as placement
import desktop_usb_profile as profile
import frame_timing


TAG = "usb-reuse:"
ARMS = ("control", "shared")
ORDER = (*ARMS, *reversed(ARMS), *ARMS)
FIELDS = ("pid", "root_exec", "child_exec", "root_rx", "root_ro", "child_rx", "child_ro",
          "root_rx_shared", "root_ro_shared", "child_rx_shared", "child_ro_shared")
ROW = re.compile(re.escape(TAG) + "".join(rf" {key}=(0|[1-9][0-9]{{0,19}})" for key in FIELDS))
LOADER = "/EFI/BOOT/BOOTX64.EFI"
OWNER = "/programs/" + release.private.BROWSER.owner
HELPER = OWNER + ".tools/" + release.private.BROWSER.name


def pin(package, stem):
    folder = Path(__file__).resolve().parents[1] / "crates" / package / "profiles"
    size, digest = (folder / ("source-desktop" + stem + ".lock")).read_text("ascii").split()
    return int(size), digest


PINNED = {
    "/system/desktop.tar": pin("orbita-linux-abi", ""),
    "/system/desktop.idx": pin("orbita-linux-abi", "-index"),
    "/system/extra.tar": pin("orbita-compat", "-extra"),
    "/system/extra.idx": pin("orbita-compat", "-extra-index"),
    OWNER: release.private.BROWSER.parent_pin,
    HELPER: release.private.BROWSER.tool_pin,
}
SYSTEM = sum(size for name, (size, _) in PINNED.items() if name.endswith(".tar"))
COMMON = {name: (name, lock[0]) for name, lock in PINNED.items()}
for _key, _size in release.DATA["yandex"].items():
    _path = OWNER + ".files/" + _key
    COMMON[_path] = (_path, _size)


def check(row, pid, arm):
    """Page counters cover successful publications, not all reads or distinct pages."""
    if (arm not in ARMS or type(pid) is not int or not 0 < pid < 1 << 32
            or type(row) is not dict or set(row) != set(FIELDS)
            or any(type(n) is not int or not 0 <= n < 1 << 64 for n in row.values())
            or row["pid"] != pid or not row["root_rx"]
            or arm == "control" and any(row[key] for key in FIELDS if key.endswith("_shared"))):
        raise ValueError("inconsistent selected image profile")
    return row


def read(before, after, pid, arm):
    """Require one complete row after the timing receipt of the same visible owner."""
    startup = profile.read(before, after, pid, 2, SYSTEM, expected=True)
    if TAG in before or after.count(TAG) != 1 or after.index(TAG) < after.index(profile.TAG):
        raise ValueError("early, missing or repeated USB reuse measurement")
    row = next((line for line in after[len(before):].splitlines(keepends=True)
                if line.startswith(TAG) and line.endswith("\n")), "")
    match = ROW.fullmatch(row.removesuffix("\n").removesuffix("\r"))
    if not match:
        raise ValueError("invalid USB reuse measurement")
    return startup, check(dict(zip(FIELDS, map(int, match.groups()), strict=True)), pid, arm)


class Dialog:
    """Bracket the first match on the host clock. Require an independent repeat."""

    def __init__(self, arm, start, released):
        if arm not in ARMS or released <= start:
            raise ValueError("unexpected USB comparison")
        self.arm, self.start, self.released = arm, start, released
        self.previous = self.first = self.confirmed = None

    def observe(self, job, frame, sample):
        prior = self.first or self.previous
        if (self.confirmed or sample.start < (prior.finish if prior else self.released)
                or sample.finish <= sample.start):
            raise ValueError("stale comparison capture")
        if "exit" in job or "failure" in job:
            raise ValueError("browser exited during USB comparison")
        if desktop_browser.choices(frame) != desktop_browser.STATES[0]:
            self.first, self.previous = None, sample
        elif self.first is None:
            self.first = sample
        elif "mount_ms" in job:
            self.confirmed = sample
        return self.confirmed is not None

    def finish(self, report, before, after, image, *, resource_pair=False):
        if self.confirmed is None:
            raise ValueError("missing two visible browser dialog samples")
        pid = report["job"]["pid"]
        # Both resource trials keep executable page sharing enabled.
        startup, reuse = read(before, after, pid, "shared" if resource_pair else self.arm)
        if resource_pair:
            report["experiment"] = "resources"
        bounds = frame_timing.bounds(self.start, self.previous, self.first)
        report.update(arm=self.arm, guest_start=startup, reuse=reuse,
                      common_fat=placement.allocation_for(image, COMMON),
                      host_observed_ns={"dialog": bounds["upper_ns"]},
                      confirmed_ns=self.confirmed.finish-self.start, result="dialog_confirmed")
        frame_timing.add(report, {"dialog": bounds})
