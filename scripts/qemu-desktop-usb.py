#!/usr/bin/env python3
"""Boot the production desktop USB profile and open the original Telegram in Files.

The only disk is the fixed write-protected USB device. No guest-side test
command is required. Welcome and login are verified using the displayed pixels.
"""
import json
from statistics import median
from pathlib import Path
import re
import runpy
import time

import desktop_usb
import frame_timing
import desktop_usb_profile as profile
import desktop_usb_reader as reader
import desktop_usb_work as work
import desktop_usb_touch as survey
import desktop_usb_local as replies
import desktop_usb_groups as sizes
import desktop_usb_csw as stages
import desktop_usb_r128 as data_groups
import desktop_usb_pairs as cases
import desktop_usb_index as index_check
import desktop_usb_index_reads as index_reads
import elf_telegram as tg
from gui_fixture import actions, arguments, gui, move_pointer, run, touch


def sibling(name):
    return runpy.run_path(str(Path(__file__).with_name(name)))


FILES = sibling("qemu-source-window.py")
CLIENT = sibling("qemu-desktop-file.py")
BUILD = sibling("make-desktop-usb.py")
LOAD = "desktop: load wayland "
WINDOW = "desktop: native window opened wayland "
STOP = CLIENT["STOP"] + (
    "desktop: builtin terminal", "desktop: files source ", "desktop-disk: stage=",
    "desktop-archive: stage=", "source-window:", "source-reader:", "desktop-reader:",
    "desktop-source:", "packages: read on demand ", "shell-clock:", "compat offloaded",
    "native: Linux", "linux: Wayland ", "desktop-usb: refused", "packages: usb observed",
)


def boot_state(text, *, sectors=desktop_usb.SECTORS, programs=1):
    desktop_usb.require_protected(text, sectors=sectors, programs=programs)
    if text.count("UEFI entry reached") != 1 or any(mark in text for mark in STOP):
        raise ValueError("not a clean desktop USB release boot")


def cold(text, *, sectors=desktop_usb.SECTORS, programs=1):
    boot_state(text, sectors=sectors, programs=programs)
    if "usb-input:" in text or "usb-action:" in text:
        raise ValueError("input receipt before launch")
    if LOAD in text or WINDOW in text or profile.TAG in text or work.TAG in text or reader.TAG in text or survey.TAG in text or replies.TAG in text or sizes.TAG in text or stages.TAG in text or data_groups.TAG in text or index_reads.TAG in text:
        raise ValueError("program ran before activation in Files")


def result(before, after, changed, reads, *, run_button=False, full_system=False, usb_profile=False, usb_work=False, usb_reader=False,
           usb_touch=False, usb_local=False, direct=False, usb_groups=False, narrow=False,
           usb_csw=False, staged=False, usb_r128=False, wide=False, archive_probe=False, usb_input=False,
           usb_action=False, programs=1):
    """Correlate the release admission and window, independent of test logging."""
    cold(before, programs=programs)
    boot_state(after, programs=programs)
    if ("usb-action:" in after) != usb_action or (usb_action and not usb_input):
        raise ValueError("unexpected desktop button work profile")
    if ("usb-input:" in after) != usb_input:
        raise ValueError("wrong USB input profile")
    if (not after.startswith(before) or not .04 < changed <= 1
            or not isinstance(reads, int) or reads <= 0):
        raise ValueError("missing display transition or read-only disk activity")
    rows = [line for line in after.splitlines() if line.startswith((LOAD, WINDOW))]
    if len(rows) != 2 or after.count(LOAD) != 1 or after.count(WINDOW) != 1:
        raise ValueError("expected a single launch")
    admitted = re.fullmatch(LOAD + r"pid=([1-9]\d*) mapping\+image=\d+ms sdk_pages=0", rows[0])
    if not admitted:
        raise ValueError("missing native desktop admission")
    pid = int(admitted[1])
    if not re.fullmatch(WINDOW + rf"pid={pid} mount_ms=\d+", rows[1]):
        raise ValueError("window does not belong to the launched program")
    if usb_profile and not (run_button and full_system):
        raise ValueError("USB launch measurements require a full system and Run")
    if archive_probe and (not run_button or full_system):
        raise ValueError("index read measurements require an indexed system and Run")
    archive = index_reads.read(before, after, pid, reads, CLIENT, expected=archive_probe)
    guest = profile.read(before, after, pid, 1, CLIENT["SYSTEM"][0], expected=usb_profile)
    activity = work.read(before, after, guest, expected=usb_work)
    probe = survey.read(before, after, guest, activity, expected=usb_touch)
    local = replies.read(before, after, guest, activity, expected=usb_local, direct=direct)
    groups = sizes.read(before, after, guest, activity, expected=usb_groups, narrow=narrow, wide=wide)
    if sum((usb_local, usb_touch, usb_groups)) > 1 or (usb_reader and usb_work):
        raise ValueError("unexpected overlapping USB profiles")
    if usb_csw and usb_r128:
        raise ValueError("mixed USB transport variants")
    pairs = data_groups.read(before, after, guest, activity, groups, expected=usb_r128, wide=wide)
    status = stages.read(before, after, guest, activity, groups, expected=usb_csw, staged=staged)
    proof = reader.read(before, after, guest, expected=usb_reader)
    return dict(program=CLIENT["MAIN"], sha256=CLIENT["PROGRAM"][1], pid=pid,
                **({"guest_index_reads": archive} if archive else {}),
                **({"guest_work": activity} if activity else {}),
                **({"guest_touch": probe} if probe else {}),
                **({"guest_local": local} if local else {}),
                **({"guest_groups": groups} if groups else {}),
                **({"guest_csw": status} if status else {}),
                **({"guest_r128": pairs} if pairs else {}),
                **({"private_reader": proof} if proof else {}),
                launched_from="files", double_clicks=int(not run_button), run_clicks=int(run_button),
                welcome_clicks=1, network=False, system_index=not full_system,
                device_reads_after_selection_bytes=reads, device_writes=0,
                changed_fraction=round(changed, 5), **({"guest_start": guest} if guest else {}))


def run_target(frame, *, second_tile=False):
    """Require the active 200x38 primary action and its white Play triangle.

    The right pane can also offer a normal Open action. A selected tile or
    a blue rectangle alone must never authorize this click.
    """
    x, y = FILES["selected_tile"](frame)
    if x != (889 if second_tile else 760) or abs(y - 344) > 8:
        raise ValueError("unexpected selected program position")
    width, _, pixels = frame

    def rgb(x, y):
        i = 3 * (y * width + x)
        return pixels[i:i+3]

    def blue(x, y):
        r, g, b = rgb(x, y)
        return 15 <= r <= 70 and 70 <= g <= 135 and b >= 185 and b - g > 70

    def white(x, y):
        return min(rgb(x, y)) > 210

    # The fixture uses the standard 1080p viewport and initial Files layout.
    for x in (1136, 1292):
        if (not all(blue(x, y) for y in (683, 701, 718))
                or blue(x, 679) or blue(x, 722)):
            raise ValueError("missing Files primary action")
    widths = (1, 3, 5, 6, 8, 10, 10, 8, 6, 5, 3, 1)
    starts = [x for x in range(1150, 1208) if all(
        blue(x-2, y) and white(x, y) and white(x+n-1, y) and blue(x+n+2, y)
        for y, n in enumerate(widths, 695))]
    if len(starts) != 1 or sum(white(x, y) for x in range(starts[0]+15, 1290)
                               for y in range(694, 709)) < 18:
        raise ValueError("missing Files Run glyph or label")
    return 1214, 701


def folder_ready(frame, name, *, programs=1):
    """Recognize populated tiles of the fixed dark desktop fixture, before filtering."""
    width, height, rgb = frame
    if (width, height) != (1920, 1080) or len(rgb) != width * height * 3:
        raise ValueError("unexpected release desktop dimensions")
    if name not in ("home", "programs"):
        raise ValueError("unknown release folder")
    if type(programs) is not int or programs not in (1, 2):
        raise ValueError("unsupported release folder inventory")
    # The home view has two blue folders. Before the exact-name filter is
    # applied, every file on the verified medium must have a dark document
    # icon. Check the first empty slot too, even on the two-program USB.
    def icon(x):
        filled = blue = 0
        for y in range(316, 340, 3):
            for col in range(x - 14, x + 14, 3):
                i = 3 * (width * y + col)
                r, g, b = rgb[i:i+3]
                filled += b > r + 12 and b > 48
                blue += b > 165 and g > r + 36 and b > g + 24
        return filled, blue

    for x in (730, 800, 848, 926):
        for y in (292, 394):
            i = 3 * (width * y + x)
            if not all(25 <= c <= 37 for c in rgb[i:i+3]):
                return False
    one, two = icon(760), icon(889)
    if name == "home":
        return one[1] >= 32 and two[1] >= 32
    if one[0] < 26 or one[1] >= 16:
        return False
    if programs == 2:
        return two[0] >= 26 and two[1] < 16 and icon(1018)[0] == 0
    return two[0] == 0


def wait_folder(capture, name, *, programs=1):
    """Do not send the next shortcut to a window with queued input."""
    deadline = time.monotonic() + 45
    while True:
        if folder_ready(capture(name), name, programs=programs):
            return
        if time.monotonic() >= deadline:
            raise TimeoutError(f"Files did not display {name} before activation")


def select(qmp, serial, key, capture, *, run_button=False, name="Telegram", sectors=desktop_usb.SECTORS, programs=1):
    gui["wait_ready"](serial, "software", 180)
    move_pointer(qmp, 1770, 120)
    key("ctrl", "shift", "n")
    wait_folder(capture, "home")
    key("ctrl", "l")
    key("ctrl", "a")
    for index, c in enumerate("/programs", start=1):
        key("slash" if c == "/" else c)
        if index % 3 == 0:
            gui["wait_for_gui_cycles"](serial, 1)
    key("ret")
    wait_folder(capture, "programs", programs=programs)
    key("ctrl", "f")
    key("ctrl", "a")
    for index, c in enumerate(name.lower(), start=1):
        key("minus" if c == "-" else c)
        if index % 3 == 0:
            gui["wait_for_gui_cycles"](serial, 1)
    # Find selects the literal match in place. In the verified two-file
    # delivery Weston is still to the right of Telegram after Ctrl+F.
    frame = capture("selected")
    second = programs == 2 and name == FILES["NAME"]
    target = run_target(frame, second_tile=second) if run_button else FILES["selected_tile"](frame)
    before = serial.read_text(errors="replace")
    cold(before, sectors=sectors, programs=programs)
    return before, target


RANKS = ("first", "second", "third")
MEDIA_POLICIES = cases.MEDIA_POLICIES
MEASURED = cases.MEASURED
WORKING = ("usb-work", "usb-touch")
POLICIES = ("base", *cases.FULL_CONTROLS, *cases.PAIRS)
FIELDS = ("press_to_window_log", "press_to_welcome", "press_to_stable_welcome",
          "button_press_to_login", "button_release_to_login")


def hover(qmp, target, serial, before, *, sectors=desktop_usb.SECTORS, programs=1):
    move_pointer(qmp, *target)
    latest = serial.read_text(errors="replace")
    cold(latest, sectors=sectors, programs=programs)
    if not latest.startswith(before):
        raise ValueError("release session changed during selection")


def press_run(qmp, target, serial, before, *, sectors=desktop_usb.SECTORS, programs=1):
    """Measure from button down. Include and report the deliberate hold."""
    hover(qmp, target, serial, before, sectors=sectors, programs=programs)
    start = time.monotonic_ns()
    qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=True))])
    time.sleep(.18)
    released = time.monotonic_ns()
    qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=False))])
    return start, released


def activate(qmp, target, serial, before):
    """Match gui_fixture.touch(twice=True), starting at the first request."""
    hover(qmp, target, serial, before)
    start = time.monotonic_ns()
    for down in (True, False, True, False):
        qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])
    return start


def observed(start, opened, first, stable, down, up, login, *, released=None):
    """Upper bounds from the host clock, including QMP and capture latency."""
    if (any(type(n) is not int for n in (start, opened, first, stable, down, up, login))
            or not 0 < start < opened < first < stable < down < up < login):
        raise ValueError("invalid input or screenshot order")
    report = dict(zip(FIELDS, (opened-start, first-start, stable-start, login-down, login-up), strict=True))
    if released is not None:
        if type(released) is not int or not start < released < opened:
            raise ValueError("invalid Files release order")
        report.update(run_hold=released-start, run_release_to_welcome=first-released)
    return report


def frame_bounds(report, run_button):
    names = FIELDS[1:] + (("run_release_to_welcome",) if run_button else ())
    events = frame_timing.checked(report, names)
    if events is not None:
        times = report["host_observed_ns"]
        first = events["press_to_welcome"]
        stable = events["press_to_stable_welcome"]
        frame_timing.after(first, times["press_to_window_log"])
        if ((stable["lower_ns"], stable["previous_end_ns"])
                != (first["accepted_start_ns"], first["upper_ns"])):
            raise ValueError("stable welcome did not confirm the first sample")
        if run_button:
            frame_timing.same_capture(first, events["run_release_to_welcome"], times["run_hold"])
        frame_timing.same_capture(events["button_press_to_login"], events["button_release_to_login"],
                                  times["button_press_to_login"] - times["button_release_to_login"])
    return events


def review_frames(folder, changed, *, run_button=False):
    """Independently check the captured selection, welcome pair and transition."""
    def shot(label):
        frame = gui["read_ppm"](folder / f"desktop-{label}.ppm")
        if frame[:2] != (1920, 1080):
            raise ValueError("unexpected release display size")
        return frame

    (run_target if run_button else FILES["selected_tile"])(shot("selected"))
    button = tg.welcome_button(shot("first"))
    welcome = shot("welcome")
    if button is None or tg.welcome_button(welcome) != button or tg.past_header(shot("pressed"), button):
        raise ValueError("inconsistent welcome evidence")
    after = shot("after-click")
    if not tg.past_header(after, button) or round(tg.transition(welcome, after, button), 5) != changed:
        raise ValueError("inconsistent login evidence")


def control_policy(variant):
    return cases.lookup(variant).control


def compare(out, variant, control_efi, trial_efi, *, run_button=False, full_system=False, cpus=1):
    """Only compare three fresh, matched pairs from these two kernel builds."""
    topology = cases.topology(cpus)
    if cpus == 2 and variant not in cases.SMP_PAIRS.values():
        raise ValueError("the AP check requires a matched SMP pair")
    control = control_policy(variant)
    hashes = {p: BUILD["identify"](efi, BUILD["file_size"](efi))[1]
              for p, efi in ((control, control_efi), (variant, trial_efi))}
    if len(set(hashes.values())) != 2:
        raise ValueError("comparison requires different release kernels")
    fields = FIELDS + ("run_hold", "run_release_to_welcome") if run_button else FIELDS
    mixed = variant in cases.ARCHIVE_TRIALS
    fixed = mixed or variant in cases.FULL_TRIALS
    if (mixed and (not run_button or full_system is not None)) or (not mixed and type(full_system) is not bool):
        raise ValueError("archive pairs require explicit per-policy system modes and Run")
    allocation = None
    indices = {policy: policy != cases.FAST_FULL if mixed else not full_system for policy in hashes}
    samples, frames = {}, {}
    guest, activities, probes = [], [], []
    archive_samples = []
    by_policy = {p: [] for p in hashes}
    local = {p: [] for p in hashes}
    groups = {p: [] for p in hashes}
    status = {p: [] for p in hashes}
    paired = {p: [] for p in hashes}
    starts, proofs = {policy: [] for policy in hashes}, []
    if variant in ("usb-pair", *MEASURED, *MEDIA_POLICIES) and not (full_system and run_button):
        raise ValueError("USB pairing requires a full system and Run")
    io = {policy: [] for policy in hashes}
    operations = {policy: [] for policy in hashes}
    for policy, digest in hashes.items():
        expected_index = indices[policy]
        rows = []
        for rank in RANKS:
            sample = f"{rank}-{policy}"
            folder = out / (sample + ("-smp" if cpus == 2 else ""))
            data = json.loads((folder / "results.json").read_text())
            if fixed:
                located = index_check.checked(data.get("common_fat"), CLIENT,
                                               shared_index=variant == cases.FAST_READS)
                if (allocation is not None and located != allocation
                        or data.get("system_files") != index_check.metadata(CLIENT, expected_index)):
                    raise ValueError("different USB allocation or unmatched system pins")
                allocation = located
            elif "common_fat" in data or "system_files" in data:
                raise ValueError("unexpected comparison medium evidence")
            if variant == cases.COMBINED or fixed:
                cases.check_evidence(data.get("topology"), cpus)
                if any(type(data.get(key)) is not int for key in
                       ("double_clicks", "run_clicks", "welcome_clicks", "device_writes")):
                    raise ValueError("invalid matched USB counters")
            elif "topology" in data:
                raise ValueError("unexpected topology outside matched comparison")
            if (data["sample"] != folder.name or data["efi_sha256"] != digest
                    or data["program"] != CLIENT["MAIN"] or data["sha256"] != CLIENT["PROGRAM"][1]
                    or data["launched_from"] != "files" or data["network"] is not False
                    or data["double_clicks"] != int(not run_button) or data["run_clicks"] != int(run_button)
                    or data["welcome_clicks"] != 1 or data["system_index"] is not expected_index
                    or data["device_writes"] != 0 or data["device_reads_after_selection_bytes"] <= 0
                    or not .04 < data["changed_fraction"] <= 1):
                raise ValueError("unmatched release sample")
            if cases.lookup(variant).switch:
                ops = data.get("device_read_operations_after_selection")
                count = data["device_reads_after_selection_bytes"]
                if (type(ops) is not int or type(count) is not int or not 0 < ops <= count // 512
                        or count < index_check.read_floor(CLIENT, expected_index) or count % 512):
                    raise ValueError("inconsistent USB device sample")
                operations[policy].append(dict(bytes=count, operations=ops))
            elif "device_read_operations_after_selection" in data:
                raise ValueError("unexpected USB pair sample")
            if policy == cases.FAST_READS:
                archive_samples.append(index_reads.check(data.get("guest_index_reads"), data.get("pid"),
                                                          data["device_reads_after_selection_bytes"], CLIENT))
            elif "guest_index_reads" in data:
                raise ValueError("unexpected indexed USB counters")
            if policy in MEASURED:
                guest.append(profile.check(data.get("guest_start"), data.get("pid"), 1, CLIENT["SYSTEM"][0]))
                starts[policy].append(guest[-1])
            elif "guest_start" in data:
                raise ValueError("unexpected guest measurement in an ordinary USB boot")
            if policy == "usb-reader":
                proofs.append(reader.check(data.get("private_reader"), guest[-1]))
            elif "private_reader" in data:
                raise ValueError("unexpected private reader in ordinary USB sample")
            if policy in (*WORKING, "usb-local", "usb-rx32", "usb-csw", "usb-r128"):
                activity = work.check(data.get("guest_work"), guest[-1])
                activities.append(activity)
                by_policy[policy].append(activity)
            elif "guest_work" in data:
                raise ValueError("unexpected USB activity outside measured kernel")
            if variant in ("usb-rx32", "usb-csw", "usb-r128"):
                groups[policy].append(sizes.check(data.get("guest_groups"), guest[-1], activity,
                                                  narrow=policy == "usb-rx32", wide=policy == "usb-r128"))
            elif "guest_groups" in data:
                raise ValueError("unexpected profile outside paired group launch")
            if variant == "usb-csw":
                status[policy].append(stages.check(data.get("guest_csw"), guest[-1], activity,
                                                   groups[policy][-1], staged=policy == variant))
                if count < CLIENT["SYSTEM"][0] + status[policy][-1]["bytes"]:
                    raise ValueError("USB file and archive exceed device traffic")
            elif "guest_csw" in data:
                raise ValueError("unexpected USB phases outside paired launch")
            if variant == "usb-r128":
                paired[policy].append(data_groups.check(data.get("guest_r128"), guest[-1], activity,
                                                        groups[policy][-1], wide=policy == variant))
                if count < CLIENT["SYSTEM"][0] + 512 * activity["sectors"]:
                    raise ValueError("paired file and archive exceed device traffic")
            elif "guest_r128" in data:
                raise ValueError("unexpected R128 counts outside paired launch")
            if variant == "usb-local":
                local[policy].append(replies.check(data.get("guest_local"), guest[-1], activity,
                                                    direct=policy == variant))
            elif "guest_local" in data:
                raise ValueError("unexpected local profile outside paired launch")
            if policy == "usb-touch":
                probes.append(survey.check(data.get("guest_touch"), guest[-1], activity))
            elif "guest_touch" in data:
                raise ValueError("unexpected page survey outside measured kernel")
            if variant in (*MEDIA_POLICIES, *MEASURED):
                count = data["device_reads_after_selection_bytes"]
                if type(count) is not int or count < CLIENT["SYSTEM"][0] or count % 512:
                    raise ValueError("inconsistent full archive device sample")
                io[policy].append(count)
            review_frames(folder, data["changed_fraction"], run_button=run_button)
            row = data["host_observed_ns"]
            if (set(row) != set(fields) or any(type(n) is not int or n <= 0 for n in row.values())
                    or not row[FIELDS[0]] < row[FIELDS[1]] < row[FIELDS[2]]
                    or row[FIELDS[3]] <= row[FIELDS[4]]):
                raise ValueError("invalid release timings")
            if run_button and (row["run_hold"] >= row["press_to_window_log"] or
                               row["run_release_to_welcome"] + row["run_hold"] != row["press_to_welcome"]):
                raise ValueError("mismatched Run press and release times")
            frames[folder.name] = frame_bounds(data, run_button)
            if fixed and frames[folder.name] is None:
                raise ValueError("the archive comparison requires QMP capture boundaries")
            rows.append(row)
        samples[policy] = rows
    medians = {p: {f: median(r[f] for r in rows) for f in fields} for p, rows in samples.items()}
    changes = [{f: b[f] - a[f] for f in fields}
               for a, b in zip(samples[control], samples[variant], strict=True)]
    report = dict(variant=variant, efi_sha256=hashes, host_median_ns=medians,
                  gesture="run" if run_button else "double",
                  paired_change_ns=changes, paired_median_ns={f: median(d[f] for d in changes) for f in fields},
                  **frame_timing.comparison(frames))
    if fixed:
        report.update(control=control, system_index_by_policy=indices, common_fat=allocation,
                      system_files={p: index_check.metadata(CLIENT, flag) for p, flag in indices.items()})
    else:
        report["system_index"] = not full_system
    if cases.lookup(variant).switch:
        # Whole-device QEMU counters from selection to login. Backend
        # operations can be merged or split independently of BOT commands.
        report["device_after_selection"] = operations
    if variant in (*MEDIA_POLICIES, *MEASURED):
        report.update(control=control, device_reads_after_selection_bytes=io)
    if variant == cases.COMBINED or fixed:
        device = reader.deltas(operations, (control, variant), ("bytes", "operations"))
        report.update(topology=topology, device_pair=device,
                      paired_spread=dict(host_ns=replies.spread(changes),
                                         device=replies.spread(device["paired_changes"])))
    if variant == cases.FAST_READS:
        report["index_reads"] = index_reads.summary(archive_samples)
    if variant == "usb-work":
        report["guest_work"] = activities
        report["guest_work_median"] = {k: median(row[k] for row in activities)
                                       for k in (*work.TIMES, *work.IO, "forks")}
    if variant == "usb-touch":
        report.update(survey.summary(probes), guest_work=by_policy,
                      work_change=reader.deltas(by_policy, WORKING, (*work.TIMES, *work.IO, "forks")))
    if variant == "usb-reader":
        report["private_readers"] = proofs
    if variant in ("usb-reader", "usb-touch", "usb-local", "usb-rx32", "usb-csw", "usb-r128"):
        report.update(guest_starts=starts,
                      device_pair=reader.deltas(operations, (control, variant), ("bytes", "operations")),
                      guest_us=reader.deltas(starts, (control, variant), profile.DURATIONS))
    elif variant in MEASURED:
        report["guest_starts"] = guest
        report["guest_median_us"] = {k: median(row[k] for row in guest) for k in profile.DURATIONS}
    if variant in ("usb-local", "usb-rx32", "usb-csw", "usb-r128"):
        report.update(guest_work=by_policy,
                      work_change=reader.deltas(by_policy, (control, variant),
                                                (*work.TIMES, *work.IO, "forks")))
        if variant == "usb-local":
            report.update(replies.summary(local, report))
        else:
            report.update(sizes.summary(groups, report, (control, variant)))
            if variant == "usb-csw":
                stages.summarize(status, report)
            if variant == "usb-r128":
                data_groups.summarize(paired, report)
    return report


def exercise(qmp, out, root, verifier, *, sample=None, run_button=False, full_system=False, usb_pair=False,
             emulated_cpu=False, usb_profile=False, local_pair=False, group_pair=False, csw_pair=False, r128_pair=False,
             check_cpus=None, shared_index=False, delivery=None):
    if delivery is not None and (not run_button or not full_system or usb_pair or sample is not None
                                 or delivery["fat32"]["sectors"] != desktop_usb.SECTORS):
        raise ValueError("expected an unmeasured two-program USB delivery")
    programs = 2 if delivery is not None else 1
    serial = root / "serial.log"
    timed = sample is not None or run_button
    key, _, capture, _ = actions(qmp, out, root, verifier, "desktop" if sample else "files")
    before, target = select(qmp, serial, key, capture, run_button=run_button, programs=programs)
    baseline = CLIENT["media_stats"](qmp, operations=usb_pair)
    released = None
    if run_button:
        start, released = press_run(qmp, target, serial, before, programs=programs)
    elif timed:
        start = activate(qmp, target, serial, before)
    else:
        touch(qmp, *target, twice=True)
    print("activated original file", CLIENT["MAIN"], flush=True)

    def current():
        log = serial.read_text(errors="replace")
        boot_state(log, programs=programs)
        if not log.startswith(before):
            raise RuntimeError("release session changed")
        return log

    deadline = time.monotonic() + (1800 if emulated_cpu else 1100)
    while WINDOW not in current():
        if time.monotonic() > deadline:
            raise TimeoutError("no native window")
        time.sleep(.01 if timed else .4)
    if timed:
        opened = time.monotonic_ns()
    print("observed native window", flush=True)
    previous = missing = None
    deadline = time.monotonic() + 200
    while time.monotonic() < deadline:
        current()
        name = "first" if previous is None else "welcome"
        if timed:
            frame, stamp = capture(name, settle=False, timed=True)
        else:
            frame = capture(name)
        button = tg.welcome_button(frame)
        if button is not None and button == previous:
            break
        if timed:
            # A moving button invalidates the pair but does not prove absence.
            if button is None:
                missing = stamp
            if previous is not None:
                # A different button invalidates the first screenshot as well.
                previous = None
                continue
            first = stamp
        previous = button
    else:
        raise TimeoutError("no stable welcome button")
    if timed:
        events = dict(press_to_welcome=frame_timing.bounds(start, missing, first),
                      press_to_stable_welcome=frame_timing.bounds(start, first, stamp))
        if run_button:
            events["run_release_to_welcome"] = frame_timing.bounds(released, missing, first)

        def verify_held():
            if tg.past_header(capture("pressed", settle=False), button):
                raise ValueError("login visible before release")

        down, up = tg.click_edges(qmp, *button[:2], before_release=verify_held)
    else:
        tg.welcome_input(qmp, *button[:2], quick=False)
    # Software emulation can take several minutes between accepted frames.
    # Only extend the observation window. Do not repeat or stretch the click.
    deadline = time.monotonic() + (520 if emulated_cpu else 200)
    missing = None
    while time.monotonic() < deadline:
        current()
        if timed:
            after, login = capture("after-click", settle=False, timed=True)
        else:
            after = capture("after-click")
        changed = tg.transition(frame, after, button)
        if changed > .04 and tg.past_header(after, button):
            break
        if timed:
            missing = login
    else:
        raise TimeoutError("no transition to login after one click")
    final = CLIENT["media_stats"](qmp, operations=usb_pair)
    reads = final[0] - baseline[0] if usb_pair else final - baseline
    policy = sample[0].partition("-")[2] if sample is not None else None
    measured = usb_profile or policy in MEASURED
    receipts = current()
    report = result(before, receipts, changed, reads, run_button=run_button, full_system=full_system, programs=programs,
                    usb_profile=measured, usb_work=policy in (*WORKING, "usb-local", "usb-rx32", "usb-csw", "usb-r128"),
                    usb_reader=policy == "usb-reader", usb_touch=policy == "usb-touch",
                    usb_local=local_pair, direct=policy == "usb-local",
                    usb_groups=group_pair or csw_pair or r128_pair, narrow=policy == "usb-rx32",
                    usb_csw=csw_pair, staged=policy == "usb-csw",
                    usb_r128=r128_pair, wide=policy == "usb-r128",
                    archive_probe=policy == cases.FAST_READS)
    if check_cpus is not None:
        report["topology"] = cases.confirm(before, receipts, check_cpus)
    if usb_pair:
        operations = final[1] - baseline[1]
        if (not 0 < operations <= reads // 512 or reads % 512
                or reads < index_check.read_floor(CLIENT, not full_system)):
            raise ValueError("inconsistent USB device operations")
        report["device_read_operations_after_selection"] = operations
    if sample is not None:
        name, digest = sample
        report.update(sample=name + ("-smp" if check_cpus == 2 else ""), efi_sha256=digest)
    if timed:
        report["host_observed_ns"] = observed(start, opened, first.finish, stamp.finish, down, up,
                                              login.finish, released=released)
        events.update(button_press_to_login=frame_timing.bounds(down, missing, login),
                      button_release_to_login=frame_timing.bounds(up, missing, login))
        frame_timing.add(report, events)
        frame_bounds(report, run_button)
    if delivery is not None:
        size, digest = delivery["image_bytes"], delivery["image_sha256"]
        if BUILD["identify"](root / "packages.img", size) != (size, digest):
            raise ValueError("published medium changed during the Telegram check")
        report.update(delivery)
    volume = desktop_usb.partition(root / "packages.img")
    CLIENT["check_media"](volume, indexed=not full_system)
    if full_system:
        BUILD["require_archive_only"](volume)
    if policy in (*cases.ARCHIVE_MODES, *cases.FULL_CONTROLS, *cases.FULL_TRIALS):
        report.update(common_fat=index_check.allocation(root / "packages.img", CLIENT, shared_index=shared_index),
                      system_files=index_check.metadata(CLIENT, not full_system))
    (out / "results.json").write_text(json.dumps(report, indent=2) + "\n")
    print("DESKTOP_USB_FILES_PASS", json.dumps(report), flush=True)


def boot_trial(args):
    # Bind the sample to the program and EFI verified on FAT readback.
    # No guest-supplied label or filename reaches the report.
    loaded = {}
    shared_index = getattr(args, "index_reads_pair", False)
    fixed = any(cases.PAIRS[trial].switch in switches(args)
                for trial in (*cases.ARCHIVE_TRIALS, *cases.FULL_TRIALS))

    def media(path):
        if loaded:
            raise ValueError("one USB boot per sample")
        order = dict(first=index_check.inputs(CLIENT, shared_index=shared_index)) if fixed else {}
        data = BUILD["build"](path, args.efi, args.system, args.index, [args.program], **order)
        files = data["files"]
        if fixed:
            index_check.check_files(CLIENT, files, BUILD["LOADER"], args.index is not None)
        if files[CLIENT["MAIN"]] != dict(zip(("bytes", "sha256"), CLIENT["PROGRAM"], strict=True)):
            raise ValueError("different program on launch medium")
        if (BUILD["DIRECTORY"] in files) != (args.index is not None):
            raise ValueError("different system profile on launch medium")
        loaded.update(files)

    def trial(qmp, out, root, verifier):
        digest = loaded[BUILD["LOADER"]]["sha256"]
        paired = {key: True for key in ("local_pair", "group_pair", "csw_pair", "r128_pair") if getattr(args, key, False)}
        if fixed:
            paired["check_cpus"] = 2 if getattr(args, "check_ap", False) else 1
            if shared_index:
                paired["shared_index"] = True
        elif getattr(args, "base_media_pair", False):
            paired["check_cpus"] = 2 if args.check_ap else 1
        exercise(qmp, out, root, verifier, sample=(args.sample, digest),
                 run_button=args.run_button, full_system=args.index is None,
                 usb_pair=bool(switches(args)), **paired)

    args.pkg = media
    return trial


def switches(args):
    return {case.switch for case in cases.PAIRS.values()
            if case.switch and getattr(args, case.switch[2:].replace("-", "_"), False)}


def main():
    parser = arguments(__doc__)
    parser.add_argument("--program", required=True, type=Path)
    parser.add_argument("--system", required=True, type=Path)
    BUILD["system_mode"](parser)
    parser.add_argument("--run-button", action="store_true",
                        help="require the visible Run action and click it once instead of the tile")
    parser.add_argument("--usb-profile", action="store_true",
                        help="require numeric launch stages after a real native view accepts pixels")
    parser.add_argument("--r128-pair", action="store_true",
                        help="compare R64 and one-command R128 groups with unchanged RX")
    parser.add_argument("--csw-pair", action="store_true",
                        help="measure BOT phases on both matched USB work kernels")
    parser.add_argument("--group-pair", action="store_true",
                        help="measure actual RX and R group sizes in both USB work kernels")
    parser.add_argument("--local-pair", action="store_true",
                        help="measure BSP replies in both matched USB work kernels")
    parser.add_argument("--touch-pair", action="store_true",
                        help="record device operations in both kernels of the stopped-page survey")
    parser.add_argument("--reader-pair", action="store_true",
                        help="record device operations in both profiled reader kernels")
    parser.add_argument("--check-ap", action="store_true",
                        help="run a separate second-CPU series and require kernel worker receipts")
    for trial in cases.FULL_TRIALS:
        parser.add_argument(cases.PAIRS[trial].switch, action="store_true",
                            help=f"compare {trial} with {cases.PAIRS[trial].control} on a matched layout")
    parser.add_argument("--index-reads-pair", action="store_true",
                        help="compare identical indexed systems with read counters in one kernel")
    parser.add_argument("--fast-index-pair", action="store_true",
                        help="compare the pinned archive and per-page index at the same physical file offsets")
    parser.add_argument("--base-media-pair", action="store_true",
                        help="count device operations in two ordinary, unprofiled USB kernels")
    parser.add_argument("--usb-pair", action="store_true",
                        help="measure read-only device operations for both full archive pair kernels")
    parser.add_argument("--sample", choices=[f"{r}-{p}" for r in RANKS for p in POLICIES],
                        help="time one matched release boot on KVM from the host")
    args = parser.parse_args()
    if args.check_ap and not cases.ap_supported(switches(args)):
        parser.error("--check-ap requires a single matched pair with a second-CPU series")
    suffix = "-smp" if args.check_ap else ""
    if args.sample and (args.cpu_accelerator != "kvm" or args.out.name != args.sample + suffix):
        parser.error("--sample requires KVM and a matching fresh output directory")
    name = args.sample.partition("-")[2] if args.sample else None
    if not cases.valid_sample(name, switches(args), profile=args.usb_profile,
                              full=args.index is None, run=args.run_button):
        parser.error("USB sample, pair, system mode, profile and Run gesture must match")
    if args.program.name != "Telegram":
        parser.error("use the original filename Telegram")
    CLIENT["validate"](args.program, CLIENT["PROGRAM"])
    args.pkg = lambda path: BUILD["build"](path, args.efi, args.system, args.index, [args.program])
    if args.sample:
        scenario = boot_trial(args)
    else:
        def scenario(qmp, out, root, verifier):
            exercise(qmp, out, root, verifier, run_button=args.run_button, full_system=args.index is None,
                     emulated_cpu=args.cpu_accelerator == "tcg", usb_profile=args.usb_profile)
    run(args, scenario, network=False, cpus=2 if args.check_ap else 1, memory_mib=3072, usb_boot=True)


if __name__ == "__main__":
    main()
