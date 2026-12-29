"""Compare six offline, clean boots with the same browser bytes and FAT locations."""
from copy import copy
import json
from pathlib import Path
import re
from statistics import median
import tempfile

import desktop_resource_counts as resources
import desktop_reuse as reuse
import frame_timing


def media_pins(report):
    media = report["media"]
    if type(media) is not dict or set(media) != {*reuse.COMMON, reuse.LOADER}:
        raise ValueError("unexpected USB contents")
    for path, item in media.items():
        if (type(item) is not list or len(item) != 2 or type(item[0]) is not int or not item[0] > 0
                or type(item[1]) is not str or not re.fullmatch(r"[0-9a-f]{64}", item[1])
                or path in reuse.COMMON and item[0] != reuse.COMMON[path][1]
                or path in reuse.PINNED and tuple(item) != reuse.PINNED[path]):
            raise ValueError("invalid media identity")
    return {key: media[key] for key in reuse.COMMON}, media[reuse.LOADER]


def sample(report, expected, *, resource_pair=False):
    if report.get("experiment", "pages") != ("resources" if resource_pair else "pages"):
        raise ValueError("incorrect browser comparison")
    job = report["job"]
    if (report["app"] != "yandex" or report["result"] != "dialog_confirmed"
            or report["arm"] != expected or report["network"] is not False
            or report["private_executable"] is not True or report["entry_only"] is not False
            or report["vendor_sha256"] != reuse.release.PROGRAMS["yandex"][0]
            or type(job) is not dict or set(job) != {"pid", "mapping_ms", "mount_ms"}
            or any(type(n) is not int or n < 0 for n in job.values())
            or type(report["disk_writes"]) is not int or report["disk_writes"] != 0
            or any(type(report[k]) is not int or not 0 < report[k] < 1 << 63 for k in
                   ("device_bytes", "operations", "hold_ns", "window_log_ns", "confirmed_ns"))
            or report["device_bytes"] % 512 or 512 * report["operations"] > report["device_bytes"]):
        raise ValueError("not a confirmed fresh browser comparison")
    bounds = frame_timing.checked(report, ("dialog",))
    if not bounds:
        raise ValueError("missing host measurements")
    event = bounds["dialog"]
    frames = report["screenshots_ns"]
    if (type(frames) is not list or not 2 <= len(frames) <= 60
            or any(type(n) is not int for n in frames)
            or any(b <= a for a, b in zip([report["hold_ns"], *frames[:-1]], frames))
            or event["previous_end_ns"] != (frames[-3] if len(frames) > 2 else None)
            or frames[-2:] != [event["upper_ns"], report["confirmed_ns"]]
            or not report["hold_ns"] <= report["window_log_ns"] < report["confirmed_ns"]
            or report["hold_ns"] > event["accepted_start_ns"]):
        raise ValueError("browser samples do not match the timeline")
    startup = reuse.profile.check(report["guest_start"], job["pid"], 2, reuse.SYSTEM)
    pages = reuse.check(report["reuse"], job["pid"], "shared" if resource_pair else expected)
    extra = {}
    if resource_pair:
        r = resources.validate(report.get("resource_counts"), job, retained=expected == "shared")
        if (not any(pages[k] for k in reuse.FIELDS if k.endswith("_shared")) or not r["first_io"]
                or r["repeat_bytes"] <= 4096 * r["repeat"]):
            raise ValueError("no evidence of page sharing and repeatable whole-file reads")
        extra = {k: r[k] for k in ("first", "first_bytes", "first_io", "repeat", "repeat_bytes",
                                    "repeat_io", "partial_bytes", "mapped", "read")}
    return dict(**extra, accepted_us=startup["accepted_us"], submitted_us=startup["submitted_us"],
                active_us=startup["active_us"], gap_us=startup["gap_us"], open_us=startup["open_us"],
                dialog_press_ns=event["upper_ns"], dialog_release_ns=event["upper_ns"]-report["hold_ns"],
                lower_press_ns=event["lower_ns"], confirmed_ns=report["confirmed_ns"],
                device_bytes=report["device_bytes"], operations=report["operations"],
                shared_pages=sum(pages[key] for key in reuse.FIELDS if key.endswith("_shared")),
                loaded_pages=sum(pages[key] for key in reuse.FIELDS if key.endswith(("_rx", "_ro"))),
                self_exec=pages["child_exec"]+pages["root_exec"])


def summarize(runs, *, resource_pair=False):
    """Report each pair, including regressions and runs without any shared pages."""
    if len(runs) != len(reuse.ORDER):
        raise ValueError("incomplete browser comparison")
    baseline = loaders = None
    rows = []
    for report, arm in zip(runs, reuse.ORDER, strict=True):
        metrics = sample(report, arm, resource_pair=resource_pair)
        media, loader = media_pins(report)
        common = media, reuse.placement.checked_files(report["common_fat"], reuse.COMMON)
        if baseline is None:
            baseline, loaders = common, {}
        if common != baseline or loaders.setdefault(arm, loader) != loader:
            raise ValueError("comparison changed executable, data or physical layout")
        rows.append(metrics)
    if loaders["control"][1] == loaders["shared"][1]:
        raise ValueError("identical loader for both arms")
    pairs = []
    for i in range(0, len(runs), 2):
        a, b = (rows[i], rows[i+1]) if reuse.ORDER[i] == "control" else (rows[i+1], rows[i])
        pairs.append({key: b[key]-a[key] for key in a})
    medians = {arm: {key: median(row[key] for row, name in zip(rows, reuse.ORDER, strict=True)
                                  if name == arm) for key in rows[0]} for arm in reuse.ARMS}
    result = dict(order=list(reuse.ORDER), samples=rows, shared_minus_control=pairs, medians=medians)
    if resource_pair:
        result.update(experiment="resources", same_requests=all(
            change[k] == 0 for change in pairs
            for k in ("first", "first_bytes", "repeat", "repeat_bytes", "partial_bytes", "read")))
    return result


def compare(args, program, boot):
    if args.out.exists() or args.efi.samefile(args.paired_efi):
        raise ValueError("require fresh output and two different loaders")
    runs = []
    resource_pair = getattr(args, "resource_pair", False)
    for i, arm in enumerate(reuse.ORDER):
        trial = copy(args)
        trial.efi = args.efi if arm == "control" else args.paired_efi
        # Keep a single recording, from the first experimental run regardless of time.
        with tempfile.TemporaryDirectory() as tmp:
            trial.out = args.out if i == 1 else Path(tmp) / "capture"
            boot(trial, program, arm=arm)
            report = json.loads((trial.out / "results.json").read_text())
            print("clean launch", i+1, arm, sample(report, arm, resource_pair=resource_pair), flush=True)
            runs.append(report)
    result = summarize(runs, resource_pair=resource_pair)
    (args.out / "comparison.json").write_text(json.dumps(dict(result=result, runs=runs), indent=2)+"\n")
    print("browser medians", result["medians"], flush=True)
