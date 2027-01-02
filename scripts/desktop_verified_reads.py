"""Compare one change on fresh read-only media. A timeout remains a failed launch."""
from copy import copy
import hashlib
import json
from pathlib import Path
import re
from statistics import median
import tempfile

import desktop_browser_button as button
import desktop_browser_typing as typing
import desktop_release as release
import desktop_resource_counts as resources
import desktop_reuse as reuse
import desktop_usb as usb


PAIRS = {"compare": "wide", "compare-sha": "sha"}
MODES = ("default", "control", *PAIRS.values(), *PAIRS)
CLIENT = release.bundle
DISCORD = "/programs/" + CLIENT.NAME
HEX = re.compile(r"[0-9a-f]{64}")


class NoWindow(ValueError):
    """Only a clean, admitted client timeout can continue the six diagnostic boots."""


def order(mode):
    pair = "control", PAIRS[mode]
    return (*pair, *reversed(pair), *pair)


def common(app, *, reporter=False):
    """Exact physical order. Pinned Yandex package assets are also matched across boots."""
    files = {k: v for k, v in reuse.PINNED.items() if k.startswith("/system/")}
    if app == "yandex":
        files[reuse.OWNER] = release.private.BROWSER.parent_pin
        files.update({reuse.OWNER + ".files/" + k: (size, None) for k, size in release.DATA[app].items()})
        files[reuse.HELPER] = release.private.BROWSER.tool_pin
        files[release.private.WIDGET_PATH] = release.private.WIDGET_PIN
    elif app == CLIENT.PROFILE:
        files[DISCORD] = CLIENT.PROGRAM
        files.update({DISCORD + ".files/" + k: pin for k, pin in CLIENT.assets(origin=True).items()})
        files[CLIENT.LIBRARY_PATH] = CLIENT.LIBRARY_PIN
        files[CLIENT.ADDON_PATH] = CLIENT.ADDON_PIN
        if reporter:
            files[CLIENT.REPORTER_PATH] = CLIENT.REPORTER_PIN
    else:
        raise ValueError("not a pinned owner")
    return files


def nonnegative(n):
    return type(n) is int and 0 <= n < 1 << 63


def media(report, app, loader):
    pins, files = report["media"], common(app, reporter=report.get("reporter_on_medium") is True)
    trace = report["usb_reads"]
    if (list(pins) != [*files, reuse.LOADER] or pins[reuse.LOADER] != loader
            or len(trace["files"]) != len(pins) or trace["matches_device_bytes"] is not True
            or trace["all_requested_bytes"] != report["device_bytes"]):
        raise ValueError("unexpected boot medium or incomplete read trace")
    fixed = {}
    previous = None
    counts = {}
    sectors = usb.LARGE_SECTORS if app == "yandex" else usb.SECTORS
    spc = usb.cluster_sectors(sectors)
    for name, row in zip(pins, trace["files"], strict=True):
        size, digest = pins[name]
        start, length = row["lba"], row["sectors"]
        commands, requested, wide = row["commands"], row["requested"], row["commands_128k"]
        unique = row["unique_sectors"]
        if (not all(map(nonnegative, (size, start, length, commands, requested, wide, unique)))
                or not size or not HEX.fullmatch(digest) or not HEX.fullmatch(row["coverage_sha256"])
                or start < usb.START or start + length > usb.START + sectors
                or previous is not None and start != previous
                or length != ((size-1)//(512*spc)+1)*spc or unique > min(requested, length)
                or wide > commands or not (commands-wide)+256*wide <= requested <= 255*commands+wide
                or bool(commands) != bool(unique)):
            raise ValueError("invalid verified USB coverage")
        previous = start + length
        counts[name] = row
        if name != reuse.LOADER:
            wanted, pin = files[name]
            if size != wanted or pin and digest != pin:
                raise ValueError("unexpected owner or asset")
            fixed[name] = (size, digest, start, length)
    return fixed, counts[reuse.OWNER if app == "yandex" else DISCORD]


def responses(report):
    """Host upper bounds from distinct confirmed frames. Never measure injection as a response."""
    dialog, page, replay = report["first_run"], report["page"], report["keyboard_replay"]
    frames = report["screenshots_ns"]
    count = len(button.URL) + 2
    if (report["result"] != "offline_page_rendered" or report["private_executable"] is not True
            or report["private_widget"]["payload_verified"] is not True
            or any(report[key] is not True for key in
                   ("interaction_confirmed", "navigation_confirmed", "javascript_confirmed"))
            or dialog["dismissed"] is not True or replay["confirmed"] is not True
            or replay["hold_ms"] != typing.HOLD_MS or replay["gap_ms"] != typing.GAP_MS
            or page["url_sha256"] != hashlib.sha256(button.URL.encode("ascii")).hexdigest()
            or page["characters"] != len(button.URL) or page["delivery_confirmed"] is not True
            or [row["action"] for row in page["presses"]] != list(button.ButtonPage.actions)
            or report["keyboard_progress"][-1]["delivered"] != count
            or any(replay[k] != count for k in ("expected_strokes", "issued_strokes", "last_checkpoint",
                                                "delivered_at_checkpoint"))
            or any(replay[k] != 0 for k in ("undelivered_at_checkpoint", "unconfirmed_tail", "extra_at_checkpoint"))):
        raise ValueError("incomplete visible browser interaction or key delivery")
    first, changed, _ = dialog["seen"]
    press = dialog["presses"][0]
    _, address, focus, document, answer = page["seen"]
    shortcut = page["presses"][1]["start_ns"]
    if (any(s["first_ns"] not in frames or s["confirmed_ns"] not in frames
            or not s["first_ns"] < s["confirmed_ns"] for s in [*dialog["seen"], *page["seen"]])
            or press["action"] != "statistics-off" or first["statistics"] is not True
            or changed["statistics"] is not False
            or not first["confirmed_ns"] < press["down_ns"] < press["up_ns"] < changed["first_ns"]
            or not address["confirmed_ns"] < shortcut < focus["first_ns"]
            or not focus["confirmed_ns"] < replay["first_key_ns"] < replay["injection_end_ns"]
            or not replay["injection_end_ns"] <= page["enter_ns"] < document["first_ns"]
            or not document["confirmed_ns"] < page["click_ns"] < page["release_ns"] < answer["first_ns"]
            or document["first_ns"] != page["page"]["upper_ns"]
            or document["first_ns"] - page["enter_ns"] != replay["first_page_upper_ns"]
            or answer["first_ns"] != page["response"]["upper_ns"]
            or answer["first_ns"] - page["release_ns"] != page["release_upper_ns"]):
        raise ValueError("unmatched actions and observed frames")
    return dict(dialog_upper_ns=first["first_ns"], toggle_upper_ns=changed["first_ns"]-press["down_ns"],
                shortcut_upper_ns=focus["first_ns"]-shortcut, enter_upper_ns=replay["first_page_upper_ns"],
                javascript_after_release_upper_ns=page["release_upper_ns"])


def sample(report, app, arm, owner):
    job, trace = report["job"], report["usb_reads"]
    timeout = report["result"] == "no_window"
    seen = report["window_log_ns"]
    frames = report["screenshots_ns"]
    counts = (*trace["files"], trace["other"])
    if any(not nonnegative(r[k]) for r in counts for k in ("commands", "requested")):
        raise ValueError("invalid SCSI counts")
    commands = sum(r["commands"] for r in counts)
    requested = 512*sum(r["requested"] for r in counts)
    if (report["app"] != app or report["verified_reads"] != arm or report["network"] is not False
            or report["disk_writes"] != 0 or report["entry_only"] is not False
            or report["retain_resources"] is not True or report["jitless_requested"] is not True
            or report["vendor_sha256"] != release.PROGRAMS[app][0] or not job.get("pid")
            or any(k in job for k in ("failure", "exit", "window_stop"))
            or "kernel_stop" in report or "origin_watch" in report
            or trace["window_observed"] is not (not timeout) or timeout != (seen is None)
            or not all(nonnegative(report[k]) and report[k] for k in ("operations", "device_bytes", "hold_ns"))
            or report["device_bytes"] % 512 or requested > report["device_bytes"]
            or not 0 < owner["commands"] <= commands or arm != "wide" and owner["commands_128k"]
            or not 2 <= len(frames) <= 96 or any(not nonnegative(n) for n in frames)
            or any(a >= b for a, b in zip([report["hold_ns"], *frames[:-1]], frames))):
        raise ValueError("invalid read comparison")
    if app == CLIENT.PROFILE and (report["private_library"] is not True or report["addon_on_medium"] is not True
                                  or report["result"] not in ("no_window", "window_candidate")):
        raise ValueError("unexpected Discord profile")
    row = dict(session_device_bytes=report["device_bytes"], session_operations=report["operations"],
               observed_commands=commands, observed_requested_bytes=requested,
               owner_commands=owner["commands"], owner_128k_commands=owner["commands_128k"],
               owner_requested_bytes=owner["requested"]*512, owner_unique_bytes=owner["unique_sectors"]*512)
    if timeout:
        if (app != CLIENT.PROFILE or "mount_ms" in job or report["guest_start"] is not None
                or not job.get("startup") or frames[-1] < 45_000_000_000 or requested != report["device_bytes"]):
            raise ValueError("not a complete unconfirmed client trial")
        return row
    if (not nonnegative(seen) or not report["hold_ns"] <= seen < frames[-1]
            or not nonnegative(job.get("mount_ms"))):
        raise ValueError("missing first window")
    start = reuse.profile.check(report["guest_start"], job["pid"], 2, reuse.SYSTEM)
    resources.validate(report["resource_counts"], job, retained=True)
    row.update(mount_ms=job["mount_ms"], window_log_ns=seen,
               **{key: start[key] for key in ("open_us", "active_us", "gap_us", "accepted_us", "submitted_us")})
    if app == "yandex":
        row.update(responses(report))
    return row


def summarize(runs, app, mode, loaders):
    sequence = order(mode)
    candidate = PAIRS[mode]
    if len(runs) != len(sequence) or loaders["control"][1] == loaders[candidate][1]:
        raise ValueError("incomplete comparison or identical kernels")
    rows, coverage, windows = [], [], []
    fixed = None
    for report, arm in zip(runs, sequence, strict=True):
        medium, owner = media(report, app, loaders[arm])
        if fixed is not None and medium != fixed:
            raise ValueError("comparison changed file identities or physical locations")
        fixed = medium
        rows.append(sample(report, app, arm, owner))
        coverage.append(owner["coverage_sha256"])
        windows.append(report["window_log_ns"] is not None)
    # Do not combine durations, or count reads to different stopping points, across unmatched outcomes.
    result = dict(app=app, order=sequence, windows=windows, measurements=rows,
                  same_owner_coverage=[coverage[i] == coverage[i+1] for i in (0, 2, 4)],
                  all_candidates_wide=all(row["owner_128k_commands"] > 0 for row, arm in
                                          zip(rows, sequence, strict=True) if arm == candidate))
    if any(windows) and not all(windows):
        return result
    result["medians"] = {name: {k: median(row[k] for row, arm in zip(rows, sequence, strict=True)
                                         if arm == name) for k in rows[0]} for name in ("control", candidate)}
    differences = []
    for i in (0, 2, 4):
        a, b = rows[i:i+2] if sequence[i] == "control" else rows[i:i+2][::-1]
        differences.append({k: b[k]-a[k] for k in a})
    result["candidate_minus_control"] = differences
    return result


def compare(args, program, boot):
    """Always keep the first candidate recording. Never choose a run by its timing."""
    candidate = PAIRS[args.verified_reads]
    images = {"control": args.verified_control_efi, candidate: args.efi}
    loaders = {arm: [path.stat().st_size, release.deb.digest(path)] for arm, path in images.items()}
    if loaders["control"][1] == loaders[candidate][1]:
        raise ValueError("expected two distinct EFI builds")
    reports = []
    for i, arm in enumerate(order(args.verified_reads)):
        trial = copy(args)
        trial.efi, trial.verified_reads = images[arm], arm
        with tempfile.TemporaryDirectory() as folder:
            trial.out = args.out if i == 1 else Path(folder) / "capture"
            timeout = False
            try:
                boot(trial, program, compare_reads=True)
            except NoWindow:
                timeout = True
            report = json.loads((trial.out / "results.json").read_text())
            if timeout != (report["result"] == "no_window"):
                raise ValueError("inconsistent launch status")
            _, owner = media(report, args.app, loaders[arm])
            print("offline boot", i+1, arm, sample(report, args.app, arm, owner), flush=True)
            reports.append(report)
    result = summarize(reports, args.app, args.verified_reads, loaders)
    (args.out / "comparison.json").write_text(json.dumps(dict(result=result, runs=reports), indent=2)+"\n")
    if not all(result["windows"]):
        raise NoWindow("client window missing, see comparison.json")
    if candidate == "wide" and not result["all_candidates_wide"]:
        raise ValueError("paired reads not observed in every candidate, see comparison.json")
