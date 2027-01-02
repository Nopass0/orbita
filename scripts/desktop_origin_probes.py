"""Bounded file request classes shared with the offline Linux comparison."""
import desktop_failure as detail

NAMES = ("settings", "state", "logs", "preferences", "version", "modules",
         "resource_modules", "blackbox", "dumps", "crashpad", "cache")
FIELDS = ("openat", "statx", "opened", "found", "missing", "denied", "other_error")
# Space, probes=, seven nameset masks and six separators.
LIMIT = len(" probes=") + 4 * len(FIELDS) + len(FIELDS) - 1


def parse(text, primary):
    if ("leader_children" not in primary.get("process_launch", {})
            or len(text.split("/")) != len(FIELDS)):
        raise ValueError("file observations outside original program")
    masks = [detail.number(value, (1 << len(NAMES)) - 1) for value in text.split("/")]
    requested, checked, opened, found, missing, denied, failed = masks
    failure = missing | denied | failed
    attempts = requested.bit_count() + checked.bit_count()
    outcomes = sum(mask.bit_count() for mask in masks[2:])
    # Opening the pinned archive must itself precede these observations.
    if (opened & ~requested or found & ~checked or failure & ~(requested | checked)
            or requested & ~(opened | failure) or checked & ~(found | failure)
            or max(attempts, outcomes) >= primary["seen"]):
        raise ValueError("inconsistent file observations")
    return {key: [name for i, name in enumerate(NAMES) if mask & (1 << i)]
            for key, mask in zip(FIELDS, masks, strict=True)}


def history(current, previous):
    if "process_launch" not in previous:
        return
    old, new = previous.get("profile_files"), current.get("profile_files")
    if ((old is None) != (new is None)
            or old and any(not set(old[key]).issubset(new[key]) for key in FIELDS)):
        raise ValueError("inconsistent file observation history")
