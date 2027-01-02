#!/usr/bin/env python3
"""Check one public TCP grant from Files against a host-local ACK peer.

Each cold boot uses exactly one protected USB image. The same release EFI
runs the ordinary launch, consent and a second ordinary launch after close.
No account entries, destinations, serial traces or packet bodies in reports.
"""
from functools import partial
import hashlib
import json
from pathlib import Path
import re
import runpy
import time

import desktop_tcp_reads
import desktop_usb
import desktop_usb_reads
import desktop_usb_profile as profile
import desktop_usb_work as work
import desktop_usb_index as layout
import desktop_usb_pairs as cases
import elf_telegram as tg
import frame_timing
from gui_fixture import actions, arguments, gui, move_pointer, run
import telegram_short_view as view

USB = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-usb.py")))
CLIENT, BUILD = USB["CLIENT"], USB["BUILD"]
LOAD, WINDOW = USB["LOAD"], USB["WINDOW"]
EXIT = "desktop job wayland exit="
TRAFFIC = ("attempts", "syn", "established", "data", "first_syn_ns", "first_data_ns")


def quiet(counters, baseline):
    if counters["leases"] < 1 or any(counters[k] != baseline[k] for k in TRAFFIC):
        raise ValueError("missing local DHCP lease or unexpected TCP activity")


def transport(counters, start, finish):
    syn, data = counters["first_syn_ns"], counters["first_data_ns"]
    if (not 0 < counters["established"] <= counters["syn"] <= counters["attempts"]
            or counters["leases"] < 1 or counters["data"] <= 0
            or not start < syn <= data <= finish):
        raise ValueError("no TCP data attributable to the confirmed launch")
    return dict(connected=counters["established"], received_bytes=counters["data"],
                action_to_first_syn_ns=syn-start, action_to_first_payload_ns=data-start)


def check_boot(log, previous):
    """Accept the unique recorded close of an earlier owner, never a crash."""
    if previous is not None:
        stops = [line for line in log.splitlines() if line.startswith(EXIT)]
        if len(stops) != 1 or not re.fullmatch(
                EXIT + rf"0 slices=[1-9]\d* pid={previous} ap_ticks=\d+ ap_calls=\d+", stops[0]):
            raise ValueError("network owner did not close normally")
        log = log.replace(stops[0], "", 1)
    USB["boot_state"](log)


PAGE_FIELDS = ("batches", "bytes", "read_us", "digest_us")
HELD_FIELDS = ("hit", "stored", "refused", "pressure", "expired")
REOPEN_FIELDS = ("network", "bytes", "matched", "bound", "free_mib")


def measurement(serial, owner, tag, fields):
    """Only closed numerical counters from this accepted window."""
    rows = [s for s in serial.splitlines() if s.startswith(tag + ":")]
    if not rows:
        return None
    pattern = rf"{tag}: pid={owner}" + "".join(
        rf" {name}=(0|[1-9][0-9]{{0,18}})" for name in fields)
    match = re.fullmatch(pattern, rows[0]) if len(rows) == 1 else None
    if not match:
        raise ValueError("malformed page measurement")
    return dict(zip(fields, map(int, match.groups()), strict=True))


def reopen_row(serial, owner, online):
    """Distinguish a missing offer from a miss at the next offline open."""
    row = measurement(serial, owner, "usb-reopen", REOPEN_FIELDS)
    if row is None:
        return None
    if (row["network"] != int(online) or not 0 <= row["bound"] <= row["matched"] <= 1
            or row["bytes"] > 128 << 20 or row["free_mib"] > 3072
            or row["matched"] and not row["bytes"]
            or online and bool(row["bytes"]) != bool(row["matched"])
            or row["bound"] and row["free_mib"] < 192):
        raise ValueError("inconsistent program cache measurement")
    return row


def removal_row(serial, owner, online, cache):
    """A collector can leave one numeric receipt for an empty offline slot."""
    row = measurement(serial, owner, "usb-pruned", ("age_ms", "reset", "free_mib"))
    if row is None:
        return None
    if (online or not cache or cache["bytes"] or cache["matched"] or cache["bound"]
            or row["reset"] > 1 or row["free_mib"] > 3072 or row["age_ms"] >= 1 << 63
            or row["reset"] and row["age_ms"]
            or not row["reset"] and row["age_ms"] < 30000 and row["free_mib"] >= 192):
        raise ValueError("inconsistent program removal measurement")
    return row


def page_row(serial, owner):
    return measurement(serial, owner, "usb-pages", PAGE_FIELDS)


def retained_row(serial, owner):
    return measurement(serial, owner, "usb-held", HELD_FIELDS)


def launch_counters(session, pid):
    """Restrict both records to the interval since the last user action."""
    if profile.TAG not in session:
        if work.TAG in session:
            raise ValueError("USB activity without startup measurement")
        return {}
    start = profile.read("", session, pid, 1, CLIENT["SYSTEM"][0], expected=True)
    counters = dict(guest_start=start)
    if work.TAG in session:
        counters["guest_work"] = work.read("", session, start, expected=True)
    return counters


def guest_launch(before, after, previous):
    """Time only messages written by the same Orbita background job."""
    check_boot(after, previous)
    if not after.startswith(before):
        raise ValueError("guest changed while launching Telegram")
    rows = [line for line in after[len(before):].splitlines() if line.startswith((LOAD, WINDOW))]
    count = r"(0|[1-9][0-9]{0,18})"
    admitted = re.fullmatch(LOAD + r"pid=([1-9][0-9]*) mapping\+image=" + count +
                            "ms sdk_pages=0", rows[0]) if len(rows) == 2 else None
    if not admitted or int(admitted[1]) == previous:
        raise ValueError("missing distinct application and window owner")
    opened = re.fullmatch(WINDOW + rf"pid={admitted[1]} mount_ms=" + count, rows[1])
    if not opened or int(opened[1]) < int(admitted[2]):
        raise ValueError("missing or out-of-order native window")
    load, window = int(admitted[2]), int(opened[1])
    return int(admitted[1]), dict(prepare_to_load=load, load_to_window=window-load,
                                  prepare_to_window=window)


def owner(before, after, previous):
    return guest_launch(before, after, previous)[0]


def consent(qmp, target, key, capture, online):
    """First entry is Cancel. Down selects Allow once only on the second boot."""
    move_pointer(qmp, *target)
    for down in (True, False):
        qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="right", down=down))])
        time.sleep(.15)
    for code in ("home", "down", "down", "right"):
        key(code)
    if online:
        key("down")
    capture("consent" if online else "cancel")
    if not online:
        key("ret")
        if USB["FILES"]["selected_tile"](capture("cancelled")) != target:
            raise ValueError("Cancel did not return to the selected file")


def stable(capture, out, name, detect, current, origin):
    """Timestamp the first of two agreeing physical screenshots, no placeholders."""
    deadline = time.monotonic() + 240
    prior = first = previous = None
    while time.monotonic() < deadline:
        current()
        frame, stamp = capture("probe", settle=False, timed=True)
        value = detect(frame)
        if not value:
            prior, previous = stamp, None
        elif value != previous:
            first, previous = stamp, value
            (out / "desktop-probe.ppm").replace(out / f"desktop-{name}.ppm")
        elif stamp.start - first.finish >= 80_000_000:
            return frame, value, frame_timing.bounds(origin, prior, first)
        time.sleep(.04)
    raise TimeoutError("no verified Telegram " + name)


def closed_tile(capture, target):
    """After a verified exit, wait for Files itself, not periodic diagnostic output."""
    limit = time.monotonic() + 30
    previous = False
    while time.monotonic() < limit:
        frame = capture("closed", settle=False)
        try:
            matches = USB["FILES"]["selected_tile"](frame) == target
        except ValueError:
            matches = False
        if previous and matches:
            return target
        previous = matches
        time.sleep(.1)
    raise TimeoutError("Files did not restore the original selection after closing Telegram")


def launch(qmp, serial, out, key, capture, target, counters, *, online, previous=None, paged=False,
           trace=None, close_request=None):
    baseline = counters.copy()
    if previous is None:
        quiet(counters, dict.fromkeys(TRAFFIC, 0))
        consent(qmp, target, key, capture, online)
    if not online:
        move_pointer(qmp, *target)
    before = serial.read_text(errors="replace")
    if previous is None:
        USB["cold"](before)
    else:
        check_boot(before, previous)
    quiet(counters, baseline)
    if trace is not None:
        trace.begin = trace.position()
    media, commands = CLIENT["media_stats"](qmp, operations=True)
    start = time.monotonic_ns()
    if online:
        key("ret")
    else:
        for down in (True, False, True, False):
            qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])

    def current():
        log = serial.read_text(errors="replace")
        check_boot(log, previous)
        if not log.startswith(before):
            raise ValueError("serial log changed")
        if not online:
            quiet(counters, baseline)
        return log

    def welcome(frame):
        button = tg.welcome_button(frame)
        box = view.surface(frame, button)
        if box and not view.navigation(frame, box):
            return button, box

    tag = "reopened-" if previous is not None else ""
    ready, (button, box), first = stable(capture, out, tag+"welcome", welcome, current, start)
    _, release = tg.welcome_input(qmp, *button[:2], quick=False)
    form, _, login = stable(capture, out, tag+"login", lambda f: view.form(f, box), current, release)
    if tg.transition(ready, form, button) <= .04:
        raise ValueError("no transition after the welcome button")
    deadline = time.monotonic() + (45 if online else 5)
    while time.monotonic() < deadline:
        current()
        if online and counters["data"] > 0:
            break
        time.sleep(.1)
    finished = current()
    pid, durations = guest_launch(before, finished, previous)
    after, count = CLIENT["media_stats"](qmp, operations=True)
    if trace is not None:
        trace.finish()
    reads, operations = after - media, count - commands
    if (not 0 < operations <= reads // 512 or reads % 512
            or online and reads < (CLIENT["SYSTEM"][0] + 4096 if paged else CLIENT["PROGRAM"][0])):
        raise ValueError("missing original program reads")
    peer = transport(counters.copy(), start, time.monotonic_ns()) if online else None
    events = dict(action_to_welcome=first, start_release_to_form=login)
    row = dict(pid=pid, network=online, tcp=peer, guest_window_ms=durations,
               read_bytes=reads, read_operations=operations,
               action="allow_once" if online else "double_click",
               host_observed_ns={key: event["upper_ns"] for key, event in events.items()})
    if close_request is not None:
        if online or previous is None or not 0 < close_request < start:
            raise ValueError("invalid close before offline reopen")
        row["close_to_action_ns"] = start - close_request
    session = finished[len(before):]
    row.update(launch_counters(session, pid))
    cache = reopen_row(session, pid, online)
    if cache is not None:
        row["program_cache"] = cache
    removal = removal_row(session, pid, online, cache)
    if removal is not None:
        row["cache_removal"] = removal
    meter = page_row(finished[len(before):], pid)
    held = retained_row(finished[len(before):], pid)
    if (meter is None) != (held is None):
        raise ValueError("incomplete page measurement")
    if meter is not None:
        row["page_meter"] = meter
        row["retention"] = held
    frame_timing.add(row, events)
    frame_timing.checked(row, events)
    return row


def valid_paged_trace(sample, archive):
    """Only the two measured volume policies accept a paged SCSI trace."""
    rank, _, policy = sample.partition("-")
    step = {"sealed": 128, "volume": 512}.get(policy)
    return rank in ("first", "second", "third") and step is not None and archive == (CLIENT["SYSTEM"][0], step)


def exercise(qmp, out, root, verifier, *, online, efi, counters, sample=None, paged=False, cpus=1,
             scsi=False, archive=None, prompt=False):
    serial = root / "serial.log"
    key, _, capture, _ = actions(qmp, out, root, verifier, "desktop")
    before, target = USB["select"](qmp, serial, key, capture)
    trace = desktop_usb_reads.Trace(root) if scsi else None
    first = launch(qmp, serial, out, key, capture, target, counters, online=online, paged=paged,
                   **({"trace": trace} if trace is not None else {}))
    runs = [first]
    if online:
        close_request = time.monotonic_ns() if prompt else None
        key("alt", "f4")
        deadline = time.monotonic() + 30
        while EXIT not in serial.read_text(errors="replace"):
            if time.monotonic() > deadline:
                raise TimeoutError("network application remained open")
            time.sleep(.1)
        check_boot(serial.read_text(errors="replace"), first["pid"])
        if prompt:
            target = closed_tile(capture, target)
        else:
            gui["wait_for_gui_cycles"](serial, 4)
            target = USB["FILES"]["selected_tile"](capture("closed"))
        runs.append(launch(qmp, serial, out, key, capture, target, counters,
                           online=False, previous=first["pid"], close_request=close_request))
    volume = desktop_usb.partition(root / "packages.img")
    CLIENT["check_media"](volume, indexed=False)
    BUILD["require_archive_only"](volume)
    report = dict(efi_sha256=efi, program=CLIENT["MAIN"], sha256=CLIENT["PROGRAM"][1],
                  device_writes=0, external_forwarding=False, peer="isolated Ethernet",
                  network_approvals=int(online), cancelled=int(not online), runs=runs)
    if paged:
        report["verification"] = "on_read"
    if sample is not None:
        report.update(sample=sample, topology=cases.confirm(before, serial.read_text(errors="replace"), cpus),
                      common_fat=layout.allocation(root / "packages.img", CLIENT))
    if sample is not None:
        for row in runs:
            if ("program_cache" in row) != sample.endswith(("-reopen", "-recent", "-slices")):
                raise ValueError("cache counters do not match the selected kernel")
    if trace is not None:
        if not online or cpus != 2 or sample is None:
            raise ValueError("unexpected TCP command profile")
        if paged and (not prompt or not valid_paged_trace(sample, archive)):
            raise ValueError("unexpected TCP command profile")
        first["scsi"] = desktop_tcp_reads.collect(trace.snapshot(), report["common_fat"],
                                                  first["read_bytes"], archive=archive)
    (out / "results.json").write_text(json.dumps(report, indent=2) + "\n")
    print("DESKTOP_FILES_TCP_PASS", json.dumps(report), flush=True)


def main():
    parser = arguments(__doc__)
    parser.add_argument("--program", required=True, type=Path)
    parser.add_argument("--system", required=True, type=Path)
    args = parser.parse_args()
    if args.cpu_accelerator != "kvm" or args.program.name != "Telegram":
        parser.error("requires KVM and the original Telegram")
    CLIENT["validate"](args.program, CLIENT["PROGRAM"])
    CLIENT["validate"](args.system, CLIENT["SYSTEM"])
    root = args.out
    root.mkdir(parents=True)
    digest = hashlib.sha256(args.efi.read_bytes()).hexdigest()
    args.pkg = lambda path: BUILD["build"](path, args.efi, args.system, None, [args.program])
    for online in (False, True):
        args.out = root / ("online" if online else "control")
        if digest != hashlib.sha256(args.efi.read_bytes()).hexdigest():
            raise ValueError("different EFI")
        run(args, partial(exercise, online=online, efi=digest), cpus=1, memory_mib=3072,
            network=False, usb_boot=True, usb_tcp=True)


if __name__ == "__main__":
    main()
