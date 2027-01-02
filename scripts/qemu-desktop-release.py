#!/usr/bin/env python3
"""Boot a fresh, offline, read-only USB image with one pinned upstream program.

The reader and Files gesture run inside Orbita. A numeric job receipt alone
is insufficient evidence of a visible application. Keep the actual frames,
including early exits and failed launches, separate from the private disk.
"""
import json
from pathlib import Path
import re
import runpy
import tempfile
import time

import desktop_browser
import desktop_browser_button
import desktop_browser_page
import desktop_child_report
import desktop_resource_counts
import desktop_release as release
import desktop_reuse as reuse
import desktop_reuse_pair as paired
import desktop_failure
import desktop_setup
import desktop_usb
import desktop_usb_reads
import desktop_verified_reads as verified_io
import desktop_vcpu
import discord_client
from gui_fixture import actions, arguments, changed, run


USB = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-usb.py")))
BUILD, DISK = USB["BUILD"], USB["CLIENT"]
EXIT = "desktop job wayland exit="
ROWS = (
    (USB["LOAD"], re.compile(r"pid=([1-9]\d*) mapping\+image=(\d+)ms sdk_pages=0")),
    (USB["WINDOW"], re.compile(r"pid=([1-9]\d*) mount_ms=(\d+)")),
    (EXIT, re.compile(r"(-?\d+) slices=(\d+) pid=([1-9]\d*) ap_ticks=\d+ ap_calls=\d+")),
)


def observe(before, after, *, final=False):
    """Accept only complete lifecycle rows for one GUI job. Never export log text."""
    if not after.startswith(before) or desktop_child_report.LOADING in before:
        raise ValueError("session changed or earlier startup receipt")
    data = after[len(before):]
    if desktop_failure.kernel_stop(after)[1] is not None:
        raise ValueError("kernel fault")
    if any(mark in data for mark in ("desktop: load telegram", "desktop: load elf ",
                                     "desktop: builtin terminal", "desktop: files source ", "compat offloaded")):
        raise ValueError("unexpected launch path")
    result = {}
    mode = False
    for line in data.splitlines(keepends=True):
        if not line.endswith("\n"):
            if final and desktop_child_report.LOADING in line:
                raise ValueError("incomplete startup sample")
            continue
        if desktop_child_report.LOADING in line:
            desktop_child_report.startup(line.removesuffix("\n").removesuffix("\r"), result)
            continue
        if desktop_child_report.MODE_TAG in line:
            # Check ordering against the same parsed lifecycle. The final
            # mode check also validates the request and rejects partial rows.
            if (mode or set(result) != {"pid", "mapping_ms"}
                    or line.rstrip("\r\n") != f"{desktop_child_report.MODE_TAG} pid={result['pid']}"):
                raise ValueError("browser mode outside queue admission")
            mode = True
            continue
        if line.startswith("usb-window-stop:"):
            desktop_failure.after_window(line.rstrip("\r\n"), result)
            continue
        if line.startswith("usb-wait:"):
            desktop_failure.consume_wait(line.rstrip("\r\n"), result)
            continue
        if line.startswith("usb-child:"):
            desktop_failure.add_child(line.rstrip("\r\n"), result)
            continue
        if line.startswith("usb-failure:"):
            result["failure"] = desktop_failure.parse(line.rstrip("\r\n"), result)
            continue
        for n, (prefix, pattern) in enumerate(ROWS):
            if not line.startswith(prefix):
                continue
            match = pattern.fullmatch(line.rstrip("\r\n")[len(prefix):])
            if not match or "exit" in result:
                raise ValueError("unexpected job format or replay")
            if n == 0 and not result:
                result.update(pid=int(match[1]), mapping_ms=int(match[2]))
            elif n == 1 and result.get("pid") == int(match[1]) and "mount_ms" not in result and "failure" not in result:
                result.update(mount_ms=int(match[2]))
            elif n == 2 and result.get("pid") == int(match[3]):
                code = int(match[1])
                if "failure" in result and (not code or result["failure"]["error"] and code != 139):
                    raise ValueError("exit disagrees with failure")
                if "window_stop" in result and code != 139:
                    raise ValueError("exit disagrees with abnormal window stop")
                result.update(exit=code, slices=int(match[2]))
            else:
                raise ValueError("desktop job identity or order changed")
    return result


def keyboard_ready(before, serial, owner, wanted, *, fast=False):
    """Require all strokes for this live window. Never retry a key."""
    # Allow the client to drain a burst independently of the time spent
    # injecting it. This only rechecks receipts and never resends input.
    for attempt in range(51 if fast else 6):
        if attempt:
            time.sleep(.04)
        current = serial.read_text(errors="replace")
        if fast and desktop_failure.kernel_stop(current)[1]:
            return False
        if not current.endswith("\n"):
            continue
        try:
            job = observe(before, current)
            if (job.get("pid") != owner or "mount_ms" not in job
                    or any(stop in job for stop in ("exit", "failure", "window_stop"))):
                return False
            proof = desktop_browser_page.delivery(before, current, job)
        except ValueError:
            # Do not send Enter. Final validation still rejects invalid records.
            return False
        first = proof["keyboard"]
        if first and (not first["delivered"] or first["protocol"]):
            return False
        rows = proof["keyboard_progress"]
        if fast and wanted == 1:
            if rows:
                return False
            if proof["keyboard_first_read"]:
                return proof["keyboard_first_read"]["focused"]
        if rows and rows[-1]["events"] >= wanted:
            return rows[-1]["events"] == rows[-1]["delivered"] == wanted
    return False


def timeline(frames, *, navigation=False, origin_watch=False):
    """Use actual monotonic capture offsets. The selected file is the initial frame."""
    if (not 1 <= len(frames) <= (96 if navigation or origin_watch else 60) or any(type(t) is not int for t in frames)
            or any(b <= a for a, b in zip([0, *frames[:-1]], frames))):
        raise ValueError("non-monotonic captures")
    rows = ["ffconcat version 1.0", "file release-selected.ppm"]
    previous = 0
    for n, elapsed in enumerate(frames):
        rows.extend([f"duration {(elapsed - previous)/1e9:.9f}", f"file release-{n:02}.ppm"])
        previous = elapsed
    return "\n".join(rows) + "\n"


def startup_observed(marks, job, frames, capture_start):
    """Bound receipt on the host, independently of the application's clock."""
    samples = job.get("startup", ())
    if len(samples) < len(marks):
        raise ValueError("lost startup samples")
    # Each serial read precedes its capture. For new rows the previous read
    # was after the penultimate completed frame. The immediately preceding
    # frame can itself be newer than a newly received row.
    lower = frames[-3] if len(frames) >= 3 else 0
    for sample in samples[len(marks):]:
        if not lower <= capture_start <= frames[-1]:
            raise ValueError("invalid startup observation interval")
        marks.append(dict(turns=sample["turns"], frame=len(frames)-1,
                          lower_ns=lower, upper_ns=capture_start))


LAUNCH_NS = 45_000_000_000
WATCH_NS = 90_000_000_000


def watch_summary(job, result, marks, continued, saw_window):
    """Correlate completed host reads with guest time, without assuming a common clock."""
    before = next((s for s in reversed(marks) if s["upper_ns"] <= LAUNCH_NS), None)
    after = next((s for s in marks if s["lower_ns"] >= LAUNCH_NS), None)
    summary = dict(launch_limit_ns=LAUNCH_NS, watch_limit_ns=WATCH_NS, continued=continued,
                   launch_result="no_window" if continued else result, observed_result=result,
                   late_window_observed=saw_window is not None and saw_window > LAUNCH_NS,
                   last_before_turn=before["turns"] if before else None,
                   first_after_turn=after["turns"] if after else None)
    if not before or not after:
        return summary
    rows = {s["turns"]: s["activity"] for s in job["startup"]}
    prior, later = rows[before["turns"]], rows[after["turns"]]
    if "clock" in prior and "clock" in later:
        elapsed = later["clock"]["elapsed_ms"] - prior["clock"]["elapsed_ms"]
        wait = prior["clock"]["main_ms"]
        summary["guest_elapsed_ms"] = elapsed
        if wait is not None:
            # The old poll might have been interrupted or replaced.
            # Passing its target is not proof that the timeout woke it.
            summary["previous_main_deadline_reached"] = elapsed >= wait
    return summary


def status(job, samples):
    if "failure" in job and "exit" not in job:
        return "failed_before_window"
    if "exit" in job:
        return "exited"
    if "pid" not in job:
        return "not_admitted"
    if "mount_ms" not in job:
        return "no_window"
    if len(samples) < 2 or min(samples[-2:]) < .03:
        return "unconfirmed_frame"
    return "window_candidate"


def verified_start(before, after, job):
    """One complete USB timing row must follow the frame of the selected job."""
    return reuse.profile.read(before, after, job.get("pid"), 2, reuse.SYSTEM, expected="mount_ms" in job)


def trial(qmp, out, root, verifier, *, app, program, pins, first_run=False, arm=None, offline_page=False,
          resource_pair=False, jitless=False, retain_resources=False, widget_file=False, widget_map=False,
          tool_trace=None, interactive_page=False, fast_typing=False, origin_watch=False,
          verified_reads="default"):
    if origin_watch and (app != release.bundle.PROFILE or release.bundle.LIBRARY_PATH not in pins
                         or first_run or arm or offline_page or tool_trace):
        raise ValueError("extended observation requires an offline pinned origin")
    serial = root / "serial.log"
    key, _, capture, _ = actions(qmp, out, root, verifier, "release")
    initial = {}

    def remember(name, **options):
        frame = capture(name, **options)
        if name == "selected":
            initial[name] = frame
        return frame

    # The Files filter needs only a prefix. No fake window or fallback app.
    query = program.name.split("_", 1)[0]
    widget = release.private.WIDGET_PATH in pins
    sectors = desktop_usb.LARGE_SECTORS if widget else desktop_usb.SECTORS
    before, target = USB["select"](qmp, serial, key, remember, name=query, run_button=True, sectors=sectors)
    measure = verified_reads != "default"
    trace = desktop_usb_reads.Trace(root) if offline_page or measure else None
    if tool_trace is not None:
        if trace is not None or app != release.private.PARENT or not any(".tools/" in key for key in pins):
            raise ValueError("read comparison requires one offline installer")
        trace = tool_trace(root)
    baseline = DISK["media_stats"](qmp, operations=True)
    start, released = USB["press_run"](qmp, target, serial, before, sectors=sectors)
    dialog = reuse.Dialog(arm, start, released) if arm else None
    frames, samples, startup_marks = [], [], []
    deadline = start + (65_000_000_000 if offline_page else LAUNCH_NS)
    limit = 96 if offline_page or origin_watch else 60
    continued = False
    probe = desktop_browser_button.ButtonPage if interactive_page else desktop_browser_page.Page
    page = probe(
        start, fast_typing=fast_typing,
        ready=lambda owner, count: keyboard_ready(before, serial, owner, count, fast=fast_typing)
    ) if offline_page else None
    saw_window = None
    browser = desktop_browser.FirstRun(start) if first_run else None
    setup = None
    if app == release.private.PARENT and any(".tools/" in key for key in pins):
        setup = desktop_setup.Setup(initial["selected"], start)

    def record(label=None):
        name = f"{len(frames):02}"
        shot, when = capture(name, settle=False, timed=True)
        frames.append(when.finish - start)
        if label:
            (out / f"release-{label}.ppm").hardlink_to(out / f"release-{name}.ppm")
        return shot, when

    def current_job():
        running, halt = desktop_failure.kernel_stop(serial.read_text(errors="replace"))
        return {} if halt else observe(before, running)

    while len(frames) < limit:
        i = len(frames)
        running, halt = desktop_failure.kernel_stop(serial.read_text(errors="replace"))
        job = observe(before, running)
        if "mount_ms" in job and saw_window is None:
            saw_window = time.monotonic_ns() - start
            if origin_watch and saw_window > LAUNCH_NS:
                # The marker can arrive during the sleep that crosses the
                # cutoff. It is already late even on the first such read.
                continued = True
                deadline = start + WATCH_NS
            if trace is not None:
                trace.first_window()
            if setup is None and browser is None:
                deadline = min(deadline, start + saw_window + 4_000_000_000)
        frame, sample = record()
        if app == release.bundle.PROFILE:
            startup_observed(startup_marks, job, frames, sample.start - start)
        if halt:
            break
        if saw_window is not None and dialog is None:
            samples.append(round(changed(initial["selected"], frame, (435, 205, 1485, 895)), 5))
        now = time.monotonic_ns()
        if now >= deadline:
            if (not origin_watch or continued or saw_window is not None
                    or now >= start + WATCH_NS or status(job, samples) != "no_window"):
                break
            continued = True
            deadline = start + WATCH_NS
        if dialog is not None:
            if dialog.observe(job, frame, sample):
                break
            if saw_window is not None:
                time.sleep(.05)
            else:
                # Sample a background frame at most once a second, but request
                # a fresh one promptly on the first accepted-window marker.
                until = time.monotonic_ns() + 1_000_000_000
                while time.monotonic_ns() < until:
                    time.sleep(.02)
                    if USB["WINDOW"] in serial.read_text(errors="replace")[len(before):]:
                        break
            continue
        if setup is not None:
            action = setup.observe(job, frame, sample)
            if action and len(frames) < limit - 1:
                label = "paused" if action == "retry" else "paused-again"
                (out / f"release-{label}.ppm").hardlink_to(out / f"release-{i:02}.ppm")
                setup.press(qmp, action, record)
            if setup.report["returned"]:
                (out / "release-returned.ppm").hardlink_to(out / f"release-{i:02}.ppm")
                break
            if "exit" in job and len(setup.report["presses"]) != 2:
                break
        elif browser is not None:
            gesture = browser.observe(job, frame, sample)
            if "exit" in job or "failure" in job:
                break
            if gesture and len(frames) < limit - 1:
                label = desktop_browser.LABELS[len(browser.report["presses"])]
                (out / f"release-{label}.ppm").hardlink_to(out / f"release-{i:02}.ppm")
                browser.press(qmp, gesture, record)
            if browser.report["dismissed"]:
                dismissed = out / "release-dismissed.ppm"
                if not dismissed.exists():
                    dismissed.hardlink_to(out / f"release-{i:02}.ppm")
                if page is not None:
                    action = page.observe(job, frame, sample)
                    if action:
                        # Six captures while typing, two confirmations and
                        # optionally a post-click view and two more samples.
                        reserve = 3 if action == "activate" else (11 if interactive_page else 8)
                        if len(frames) > limit - reserve:
                            break
                        if action == "activate":
                            (out / "release-button.ppm").hardlink_to(out / f"release-{i:02}.ppm")
                        page.press(qmp, action, record, current_job=current_job)
                    if page.report["rendered"] or page.report.get("input_blocked"):
                        break
                elif sample.start >= start + browser.report["confirmed_ns"] + 8_000_000_000:
                    break
        elif "exit" in job:
            break
        active = browser and saw_window and (page or len(browser.report["presses"]) < 3)
        # Two prompt, separate samples after release. Resume normal
        # polling if the page is slow to avoid consuming its frame budget.
        if page and "release_ns" in page.report and frames[-1] - page.report["release_ns"] < 150_000_000:
            time.sleep(.02)
        else:
            pause = .25 if i < 16 or active else 1
            if continued:
                # Reserve captures for a late pair without changing the
                # frequency or budget of the original 45-second probe.
                pause = .25 if saw_window is not None else 1.5
                pause = min(pause, max(0, deadline - time.monotonic_ns()) / 1e9)
            time.sleep(pause)
    (out / "release-last.ppm").hardlink_to(out / f"release-{len(frames)-1:02}.ppm")
    # The public recording remains useful even if a later receipt is rejected.
    (out / "capture.ffconcat").write_text(timeline(frames, navigation=offline_page, origin_watch=origin_watch), encoding="ascii")
    after, halt = desktop_failure.kernel_stop(serial.read_text(errors="replace"))
    desktop_usb.require_protected(after, sectors=sectors)
    job = observe(before, after, final=True)
    origin = app == release.bundle.PROFILE
    if "startup" in job:
        if ("activity" in job["startup"][0]) != origin or page is None and not origin:
            raise ValueError("unexpected offline startup samples")
        if origin:
            services = job["startup"][0]["activity"].get("services", {})
            if ("addon" in services) != (release.bundle.ADDON_PATH in pins):
                raise ValueError("unexpected offline extension profile")
    reads, requests = (b-a for a, b in zip(baseline, DISK["media_stats"](qmp, operations=True), strict=True))
    if trace is not None:
        trace.finish()
    if min(reads, requests) < 0 or reads % 512:
        raise ValueError("invalid device accounting")
    for name, pin in pins.items():
        if BUILD["readback"](root / "packages.img", name) != pin:
            raise ValueError("read-only image changed")
    result = setup.result(job) if setup else status(job, samples)
    if browser is not None:
        result = browser.result(job)
    report = dict(app=app, result=result, job=job, network=False, disk_writes=0, device_bytes=reads,
                  operations=requests, hold_ns=released-start, window_log_ns=saw_window,
                  screenshots_ns=frames, changed_fraction=samples, media=pins,
                  vendor_sha256=release.PROGRAMS[app][0],
                  private_executable=any(".tools/" in key and key not in
                                         (release.bundle.LIBRARY_PATH, release.bundle.ADDON_PATH)
                                         for key in pins),
                  entry_only=not any(".files/" in key or ".tools/" in key for key in pins))

    if origin:
        if origin_watch:
            report["origin_watch"] = watch_summary(job, result, startup_marks, continued, saw_window)
            if continued and result in ("window_candidate", "unconfirmed_frame"):
                # Keep terminal failures and exits distinct. A late frame
                # pair is evidence only and must never validate the launch.
                result = report["result"] = "no_window"
        if startup_marks:
            prefix = job.get("startup", ())[:len(startup_marks)]
            if [s["turns"] for s in prefix] != [s["turns"] for s in startup_marks]:
                raise ValueError("inconsistent startup observations")
            report["startup_observed"] = startup_marks
        report["private_library"] = release.bundle.LIBRARY_PATH in pins
        if release.bundle.ADDON_PATH in pins:
            # Media evidence only. Runtime probes remain distinct.
            report["addon_on_medium"] = True
        if release.bundle.REPORTER_PATH in pins:
            report["reporter_on_medium"] = True
        # Count periodic reports, never their payload or guest-generated text.
        report["gui_reports"] = sum("gui stats updates_per_s=" in row and row.endswith("\n")
                                    for row in after[len(before):].splitlines(keepends=True))

    def save():
        try:
            if app == release.bundle.PROFILE:
                report["linkage"] = discord_client.linkage(program)
            if measure:
                report["verified_reads"] = verified_reads
                if not halt:
                    report["guest_start"] = verified_start(before, after, job)
                report["usb_reads"] = trace.result(pins, sectors, reads, widths=True)
            elif trace is not None:
                report["usb_reads"] = trace.result(pins, sectors, reads)
        finally:
            # A malformed private trace must not destroy the launch evidence.
            (out / "results.json").write_text(json.dumps(report, indent=2)+"\n")

    if halt:
        # A kernel halt is terminal even if an earlier frame looked valid.
        # Some later application receipts may never have been emitted.
        report.update(result="kernel_stopped", kernel_stop=halt,
                      interaction_confirmed=False, navigation_confirmed=False)
        save()
        raise ValueError(f"kernel stopped during desktop launch ({halt['kind']})")
    verified = desktop_child_report.widget(before, after, job, widget, file_reads=widget_file,
                                            file_maps=widget_map)
    mappings = desktop_child_report.widget_maps(before, after, job, widget, verified)
    if widget:
        report["private_widget"] = {"staged": True, "payload_verified": verified,
                                    "mappings": mappings,
                                    "file_reads": widget_file if verified is not None else None,
                                    "file_maps": widget_map if verified is not None else None}
    if setup is not None:
        report["setup"] = setup.report
        report["interaction_confirmed"] = result in ("installer_cancelled", "installer_cancel_observed")
        report["clean_exit"] = job.get("exit") == 0 and "failure" not in job
        report["installation_completed"] = False
    if browser is not None:
        report["first_run"] = browser.report
        report["interaction_confirmed"] = len(browser.report["seen"]) == 3
        report["navigation_confirmed"] = False
    if page is not None:
        result = page.result(job)
        # Same periodic marker as wait_for_gui_cycles. Only count
        # complete rows. This is a liveness hint, not a frame count.
        report["gui_reports"] = sum("gui stats updates_per_s=" in row and row.endswith("\n")
                                    for row in after[len(before):].splitlines(keepends=True))
        report.update(desktop_browser_page.delivery(before, after, job))
        report["child_history"] = desktop_child_report.read(before, after, job)
        report.update(page=page.report, result=result, navigation_confirmed=result == "offline_page_rendered")
        if interactive_page:
            report["javascript_confirmed"] = report["navigation_confirmed"] and "response" in page.report
        if page.replay:
            report["keyboard_replay"] = page.replay.summary(page.report, report)
            print("fast keyboard replay", report["keyboard_replay"], flush=True)
    if page is not None or app == release.bundle.PROFILE:
        report["jitless_requested"] = desktop_child_report.jitless(before, after, job, jitless)
    retained = retain_resources or (resource_pair and arm == "shared")
    counts = desktop_resource_counts.parse(before, after, job, retained=retained)
    if retain_resources:
        report["retain_resources"] = True
        if "mount_ms" in job and counts is None:
            raise ValueError("missing first-frame data mapping counts")
    if counts is not None:
        report["resource_counts"] = counts
    if dialog is not None:
        dialog.finish(report, before, after, root / "packages.img", resource_pair=resource_pair)
        result = report["result"]
    if browser is not None and "mount_ms" not in job:
        # Report the earlier failure, not an address-field error. No mouse
        # gesture or page evidence is admissible without a mounted owner.
        result = report["result"] = status(job, samples)
    try:
        # Sample the failed single-CPU trial only after the timed recording
        # and disk counters are final. Activity cannot validate a launch.
        if ((page is not None or origin) and result == "no_window" and job.get("startup")
                and "mount_ms" not in job):
            report["timeout_cpu"] = desktop_vcpu.sample(qmp)
    finally:
        save()
    print("upstream desktop result", app, result, job, flush=True)
    # The Discord probe tests two visible gestures on a disconnected installer.
    # A nonzero vendor exit is separately reported. No result implies a completed install.
    confirmed = report["interaction_confirmed"] if setup else result == "window_candidate"
    if browser is not None:
        confirmed = result == "first_run_dismissed"
    if page is not None:
        confirmed = report["navigation_confirmed"] and report["interaction_confirmed"]
    if dialog is not None:
        confirmed = result == "dialog_confirmed"
    if browser is not None and "mount_ms" not in job:
        raise ValueError(f"upstream browser launch unconfirmed ({result})")
    if widget and verified is not True:
        raise ValueError("private browser payload not verified in the guest")
    if fast_typing and not report["keyboard_replay"]["confirmed"]:
        raise ValueError("rapid keyboard delivery or visible JavaScript response not confirmed")
    if measure and origin and result == "no_window" and reads and requests:
        raise verified_io.NoWindow("pinned client has no window")
    if not confirmed or reads == 0 or requests == 0:
        raise ValueError("upstream desktop interaction not confirmed")


def verify_inputs(pins, app, program, resources, tools=(), *, widget=None, origin=None, addon=None, reporter=None):
    """Check the one selected program and the complete, fixed set of required data."""
    key = BUILD["program_path"](program)
    expected = {key: (release.PROGRAMS[app][3], release.deb.digest(program))}
    sizes = release.resource_sizes(app, origin=origin is not None)
    for owner, name, source in resources:
        if owner != program.name or name not in sizes:
            raise ValueError("incorrect program data owner")
        path = key + ".files/" + name
        if path in expected:
            raise ValueError("duplicate program data")
        expected[path] = (sizes[name], release.deb.digest(source))
    if resources and len(expected) != len(sizes) + 1:
        raise ValueError("incomplete program data")
    if tools:
        (source, path), locks = release.private.binding([program], tools)
        if (not resources or program.name != Path(release.PROGRAMS[app][2]).name
                or expected[key] != locks[key]
                or release.deb.digest(source) != locks[path][1]):
            raise ValueError("incorrect executable pair")
        expected[path] = locks[path]
    if widget is not None:
        source, path = release.private.widget_binding([program], tools, widget)
        if (source.stat().st_size, release.deb.digest(source)) != release.private.WIDGET_PIN:
            raise ValueError("incorrect browser library")
        expected[path] = release.private.WIDGET_PIN
    if reporter is not None and addon is None:
        raise ValueError("missing private addon for reporter")
    if addon is not None and origin is None:
        raise ValueError("missing origin for private addon")
    if origin is not None:
        if app != release.bundle.PROFILE or tools or widget is not None:
            raise ValueError("incorrect private origin")
        source, path = release.bundle.binding([program], origin)
        expected[path] = (source.stat().st_size, release.deb.digest(source))
        if addon is not None:
            source, path = release.bundle.binding([program], addon, addon=True)
            expected[path] = (source.stat().st_size, release.deb.digest(source))
        if reporter is not None:
            source, path = release.bundle.binding([program], reporter, reporter=True)
            expected[path] = (source.stat().st_size, release.deb.digest(source))
    if app == release.bundle.PROFILE:
        release.bundle.check_medium(expected, resources, origin=origin is not None,
                                    addon=addon is not None, reporter=reporter is not None)
    if expected != {name: pin for name, pin in pins.items() if name.startswith("/programs/")}:
        raise ValueError("unexpected program or data on USB")


def boot(args, program, *, arm=None, compare_reads=False):
    pins = {}
    private = getattr(args, "origin_root", None) is not None
    resources = release.resources_for(args.app, program, origin=private) if args.resources else []
    tools = release.tools_for(args.app, program) if args.updater_root or args.crashpad_root else []

    widget = tools[0][2].with_name(release.private.WIDGET) if args.widget else None
    origin = addon = reporter = None
    if getattr(args, "origin_reporter", False) and not getattr(args, "origin_addon", False):
        raise ValueError("--origin-reporter requires --origin-addon")
    if root := getattr(args, "origin_root", None):
        if program != root / release.bundle.NAME or args.app != release.bundle.PROFILE or not args.resources:
            raise ValueError("incorrect standalone client")
        origin = root / (program.name + ".tools") / release.bundle.LIBRARY
        if getattr(args, "origin_addon", False):
            addon = origin.with_name(release.bundle.ADDON)
        if getattr(args, "origin_reporter", False):
            reporter = origin.with_name(release.bundle.REPORTER)
    elif getattr(args, "origin_addon", False):
        raise ValueError("--origin-addon requires --origin-root")

    def media(image):
        if pins:
            raise ValueError("require one fresh boot")
        first = tuple(reuse.COMMON) if arm else ()
        if compare_reads:
            first = tuple(verified_io.common(args.app, reporter=reporter is not None))
        report = BUILD["build"](image, args.efi, args.system, args.index, [program],
                                extra=args.extra, resources=resources, tools=tools, widget=widget, origin=origin, addon=addon,
                                reporter=reporter, first=first)
        pins.update({name: (row["bytes"], row["sha256"]) for name, row in report["files"].items()})
        verify_inputs(pins, args.app, program, resources, tools, widget=widget, origin=origin, addon=addon, reporter=reporter)
        if compare_reads:
            # Trace slots must follow the exact physical order checked after launch.
            pins[reuse.LOADER] = pins.pop(reuse.LOADER)

    verified_reads = getattr(args, "verified_reads", "default")
    args.pkg = media
    run(args, lambda *a: trial(*a, app=args.app, program=program, pins=pins, first_run=args.first_run,
                               arm=arm, offline_page=args.offline_page, resource_pair=args.resource_pair,
                               interactive_page=args.interactive_page, fast_typing=args.fast_typing,
                               jitless=args.jitless, retain_resources=args.retain_resources,
                               widget_file=args.widget_file, widget_map=args.widget_map,
                               origin_watch=getattr(args, "origin_watch", False), verified_reads=verified_reads),
        network=False, cpus=1, memory_mib=3072, usb_boot=True, usb_read_proof=args.offline_page or verified_reads != "default")


def page_requirements(args):
    """Keep the same pinned widget and offline checks with default V8 arguments."""
    mode = getattr(args, "verified_reads", "default")
    if bool(getattr(args, "verified_control_efi", None)) != (mode in verified_io.PAIRS):
        return "paired --verified-reads requires its own --verified-control-efi"
    if mode != "default":
        pinned = ((args.app == "yandex" and args.crashpad_root)
                  or (args.app == release.bundle.PROFILE and args.origin_root))
        if (mode not in verified_io.MODES or not pinned or not args.resources
                or not args.retain_resources or args.paired_efi or args.resource_pair
                or args.cpu_accelerator != "kvm"):
            return "--verified-reads requires KVM and a single retained pinned owner"
        if mode in verified_io.PAIRS and (args.origin_watch or not (
                args.app == "yandex" and args.fast_typing
                or args.app == release.bundle.PROFILE and args.origin_addon and args.jitless)):
            return "paired --verified-reads requires fast interactive Yandex or the 45s jitless Discord addon trial"
    if getattr(args, "origin_watch", False) and not (
            getattr(args, "origin_root", None) and args.app == release.bundle.PROFILE and args.resources):
        return "--origin-watch requires discord-client with --origin-root and --resources"
    if getattr(args, "fast_typing", False) and not getattr(args, "interactive_page", False):
        return "--fast-typing requires --interactive-page"
    if getattr(args, "interactive_page", False) and not (
            args.app == "yandex" and args.offline_page and args.jitless and args.widget_map):
        return "--interactive-page requires offline Yandex with --jitless and --widget-map"
    if args.widget_map and not args.widget_file:
        return "--widget-map requires --widget-file"
    if args.widget_file and not args.widget:
        return "--widget-file requires --widget"
    if args.widget and not (args.jitless or args.widget_map):
        return "--widget requires --jitless or --widget-map"
    if args.widget and not args.offline_page:
        return "--widget requires --offline-page"
    if args.jitless and not args.offline_page:
        if (getattr(args, "app", None) != release.bundle.PROFILE
                or not getattr(args, "origin_root", None) or not args.resources):
            return "--jitless requires --offline-page or the pinned --origin-root and --resources"
    if args.offline_page and not args.first_run:
        return "--offline-page requires --first-run"
    if args.first_run and not args.crashpad_root:
        return "--first-run requires --crashpad-root"
    return None


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--app", choices=tuple(release.PROGRAMS), required=True)
    parser.add_argument("--resources", action="store_true",
                        help="add only the selected release's reviewed data files")
    for flag in ("--system", "--index", "--extra"):
        parser.add_argument(flag, type=Path)
    parser.add_argument("--verified-reads", choices=verified_io.MODES, default="default",
                        help="measure one pinned owner or compare three pairs of isolated offline boots")
    parser.add_argument("--verified-control-efi", type=Path,
                        help="same features without the read-width or SHA-256 dispatch change")
    parser.add_argument("--retain-resources", action="store_true",
                        help="expect desktop-usb-apps to reuse full, read-only mappings in one boot")
    parser.add_argument("--resource-pair", action="store_true",
                        help="compare repeated data mappings while both kernels share executable pages")
    parser.add_argument("--paired-efi", type=Path,
                        help="compare --efi control to this shared-page EFI in six fresh offline boots")
    parser.add_argument("--widget-map", action="store_true",
                        help="require original bytes on read-only non-executable file mappings")
    parser.add_argument("--widget-file", action="store_true",
                        help="require original file reads while the native module remains mapped")
    parser.add_argument("--widget", action="store_true",
                        help="include the reviewed browser module for the offline test with --jitless or --widget-map")
    parser.add_argument("--jitless", action="store_true",
                        help="require the pinned program's --js-flags=--jitless launch receipt")
    parser.add_argument("--fast-typing", action="store_true",
                        help="exercise real key presses at up to 50 characters/s during --interactive-page")
    parser.add_argument("--interactive-page", action="store_true",
                        help="check a local JavaScript click response after --offline-page")
    parser.add_argument("--offline-page", action="store_true",
                        help="type an offline HTML document in the original browser after --first-run")
    parser.add_argument("--first-run", action="store_true",
                        help="verify and disable both options in the offline Yandex dialog before continuing")
    roots = parser.add_mutually_exclusive_group()
    roots.add_argument("--crashpad-root", type=Path, help="folder created by desktop_release.py --with-crashpad")
    roots.add_argument("--updater-root", type=Path, help="folder created by desktop_release.py --with-updater")
    roots.add_argument("--origin-root", type=Path, help="folder created by desktop_release.py --with-origin")
    parser.add_argument("--origin-watch", action="store_true",
                        help="observe a timed-out pinned client up to 90s without accepting a late window")
    parser.add_argument("--origin-reporter", action="store_true",
                        help="include only the verified child from --with-origin-reporter")
    parser.add_argument("--origin-addon", action="store_true",
                        help="mount the pinned updater.node from --with-origin-addon for offline use")
    args = parser.parse_args()
    if args.origin_reporter and not args.origin_addon:
        parser.error("--origin-reporter requires --origin-addon")
    if args.origin_addon and not args.origin_root:
        parser.error("--origin-addon requires --origin-root")
    indexed = args.app in ("yandex", release.bundle.PROFILE)
    if any(bool(path) != indexed for path in (args.system, args.index, args.extra)):
        parser.error("only Yandex and the Discord client need both complete indexed volumes")
    if message := page_requirements(args):
        parser.error(message)
    if args.retain_resources and (not args.resources or args.paired_efi or args.resource_pair):
        parser.error("--retain-resources requires --resources and a single EFI")
    if args.resource_pair and not args.paired_efi:
        parser.error("--resource-pair requires --paired-efi")
    if args.paired_efi and (not args.crashpad_root or args.first_run or args.cpu_accelerator != "kvm"):
        parser.error("--paired-efi requires --crashpad-root, KVM and no --first-run")
    if args.crashpad_root:
        if args.app != "yandex" or not args.resources:
            parser.error("--crashpad-root requires Yandex and --resources")
        program = args.crashpad_root / release.private.BROWSER.owner
        if args.verified_control_efi:
            verified_io.compare(args, program, boot)
        elif args.paired_efi:
            paired.compare(args, program, boot)
        else:
            boot(args, program)
    elif args.origin_root:
        if args.app != release.bundle.PROFILE or not args.resources:
            parser.error("--origin-root requires discord-client and --resources")
        program = args.origin_root / release.bundle.NAME
        if args.verified_control_efi:
            verified_io.compare(args, program, boot)
        else:
            boot(args, program)
    elif args.updater_root:
        if args.app != release.private.PARENT or not args.resources:
            parser.error("--updater-root requires Discord and --resources")
        boot(args, args.updater_root / release.private.PARENT)
    else:
        with tempfile.TemporaryDirectory() as directory:
            boot(args, release.download(args.app, Path(directory), resources=args.resources))
