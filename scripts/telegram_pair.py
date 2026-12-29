#!/usr/bin/env python3
"""Compare four cold KVM boots in ABBA order. Negative time deltas favour the enabled policy."""
import argparse
import json
import math
from pathlib import Path
import runpy
from statistics import mean

if __package__:
    from . import elf_telegram, frame_timing, telegram_stack, telegram_tlb
else:
    import elf_telegram
    import frame_timing
    import telegram_stack
    import telegram_tlb


HERE = Path(__file__).parent
_runner = runpy.run_path(str(HERE / "qemu-elf.py"))
cold_observations = _runner["cold_observations"]
input_observations = _runner["input_observations"]
BOOTS = ("measure", "baseline1", "baseline2", "repeat")
ENABLED = ("measure", "repeat")
FRAME_EVENTS = ("launch_to_visible", "launch_to_stable_controls", "launch_to_login", "release_to_login",
                "release_to_settings", "settings_to_panel", "release_to_returned", "dismiss_to_login",
                "release_to_closed", "close_to_desktop")


def counter(row, key, minimum=1):
    value = row[key]
    if type(value) is not int or not minimum <= value < (1 << 64):
        raise ValueError(f"invalid {key}: {value!r}")
    return value


def transfer(medium, guest):
    """Compare the transfer after Enter, excluding unrelated reads at boot."""
    body, length, physical = elf_telegram.profile_geometry()
    before = counter(medium, "before_enter", 0)
    first = counter(medium, "first_bytes")
    read = counter(medium, "read_bytes")
    metadata = counter(medium, "metadata_bytes", 0)
    if (medium["device"] != "p" or "usb" in medium or "usb" in guest
            or before != counter(medium, "before_menu", 0) or before >= physical
            or counter(medium, "after_read") - before != read
            or counter(medium, "file_bytes") != length
            or first != (length - body + 511) // 512 * 512
            or read - physical != metadata or metadata >= (8 << 20)):
        raise ValueError("inconsistent cold package read")
    geometry = dict(file_bytes=length, first_bytes=first, read_bytes=read)
    if "ahci" in medium or "ahci" in guest:
        for row in (medium["ahci"], guest["ahci"]):
            if (counter(row, "bytes") != physical - first
                    or not elf_telegram.valid_ahci_commands(
                        physical - first, counter(row, "commands"), counter(row, "paired", 0),
                        counter(row, "quads", 0) if "quads" in row else 0)):
                raise ValueError("invalid AHCI transfer")
        if medium["ahci"] != guest["ahci"]:
            raise ValueError("conflicting AHCI counters")
        geometry["ahci"] = medium["ahci"]
    return geometry


def frame_bounds(report):
    """Reconcile exact capture boundaries with independently rounded host milestones."""
    events = frame_timing.checked(report, FRAME_EVENTS, milliseconds=True)
    if events is None:
        return
    host = report["host_timings_ms"]
    visible, stable = events["launch_to_visible"], events["launch_to_stable_controls"]
    if stable["previous_end_ns"] is None:
        raise ValueError("missing confirmation of stable Telegram controls")
    frame_timing.after(stable, visible["upper_ns"])
    launch, release = events["launch_to_login"], events["release_to_login"]
    up = launch["upper_ns"] - release["upper_ns"]
    frame_timing.same_capture(launch, release, up)
    if up <= 0 or round(up / 1_000_000, 3) != host["launch_to_input_up"]:
        raise ValueError("login sample disagrees with the first click")
    for event, marker in ((visible, "launch_to_frame"), (launch, "launch_to_input_repaint")):
        first = event["accepted_start_ns"] if event["previous_end_ns"] is None else event["lower_ns"]
        if round(first / 1_000_000, 3) < host[marker]:
            raise ValueError("Telegram capture before the host log observation")


def cold_launch(report, *, parallel=False, demand=False):
    """Recheck the runner's milestones and the complete interaction after the first frame."""
    other_modes = ("relaunch", "telegram_click_recording", "telegram_preview_capture",
                   "telegram_dock_restore", "telegram_tcp", "telegram_keyboard")
    wire = report["guest_timings"].get("admission_format")
    if (report["suite"] != "telegram-desktop" or report["accelerator"] != "kvm"
            or counter(report, "cpus") != (2 if parallel else 1) or counter(report, "memory_mib") != 3072
            or report["telegram_native"] is not True or report["telegram_direct"] is not True
            or report["telegram_settings_closed"] is not True or report["elf_stats"] is not False
            or report["telegram_launcher"] != "launcher.ppm"
            or report["telegram_confirm"] != "enter"
            or wire not in (None, "TG1")
            or report["checks"] != elf_telegram.native_checks(compact=wire == "TG1", demand=demand)
            or (report["launch_medium"].get("mode") == "demand-libraries") != demand
            or ("library_reads" in report["guest_timings"]) != demand
            or any(key in report for key in other_modes)):
        raise ValueError(f"expected KVM launcher and Settings with {2 if parallel else 1} CPUs and 3072 MiB")
    if not parallel and "parallel" in report["guest_timings"]:
        raise ValueError("unexpected parallel counters in a single CPU comparison")
    host = report["host_timings_ms"]
    cold = cold_observations(host, report["guest_timings"], report["launch_medium"])
    if ("first_click" in report or "launch_to_input_down" in host or "launch_to_input_up" in host):
        click = report.get("first_click")
        if (not isinstance(click, dict) or click.get("mode") not in ("short", "standard")
                or any(type(value) is bool for value in click.values())
                or click != input_observations(host, click["mode"] == "short")):
            raise ValueError("first click summary differs from measurements")
    summary = report["cold_launch"]
    if summary != cold or any(type(v) is bool for v in summary.values()):
        raise ValueError("cold launch summary differs from measurements")
    for key in ("press_to_repaint", "release_to_repaint", "release_to_login", "release_to_settings",
                "settings_to_panel", "release_to_returned", "dismiss_to_login", "release_to_closed",
                "close_to_desktop"):
        t = host[key]
        if type(t) not in (int, float) or not math.isfinite(t) or t <= 0:
            raise ValueError(f"invalid {key}")
    frame_bounds(report)
    return cold


def batch_handoffs(guest, cfg, expected, budget=None):
    """A handoff requires a worker syscall after 64 replies before the first configure."""
    count = counter(guest, "batch_handoffs", 0)
    limit = 128 if budget is None else budget
    stop = guest["stop"]
    if budget is not None or "batch_limit" in guest or "batch_limit" in stop:
        if limit != counter(guest, "batch_limit") or limit != counter(stop, "batch_limit"):
            raise ValueError("wrong preconfigure worker budget")
    if budget is not None and (count < 128 or (limit == 256 and count == 128)):
        raise ValueError("worker budget comparison did not exercise the boundary")
    calls = counter(guest, "calls")
    worker = guest["runtime_us"]["by_stop"]["syscall"]["worker"]
    if ((count > 0) != expected or count != counter(guest["stop"], "batch_handoffs", 0)
            or calls > counter(guest["stop"], "calls")
            or count > min(limit, calls // 65, counter(worker, "full", 0), counter(cfg, "syscalls", 0),
                           counter(cfg, "local", 0) // 64)):
        raise ValueError("unexpected preconfigure batch handoffs")
    return count


def batch_turns(guest, enabled, leader, handoffs):
    """A third interval takes a full handoff and two extensions of the same leader."""
    rows = (guest, guest["stop"])
    if any(counter(row, "batch_limit") != 128 for row in rows):
        raise ValueError("expected the ordinary worker handoff limit")
    if any(("batch_turns" in row) != enabled for row in rows):
        raise ValueError("wrong batch turn profile")
    if not enabled:
        return 0
    count = counter(guest, "batch_turns")
    if count != counter(guest["stop"], "batch_turns") or count > min(handoffs, leader // 2):
        raise ValueError("invalid third leader intervals")
    return count


def serial_logs(guest, expected=None):
    """Measure the two log intervals within admission on the guest clock."""
    mode = guest["serial_mode"]
    if mode not in ("kvm-out", "rep") or (expected is not None and mode != expected):
        raise ValueError(f"unexpected serial mode {mode!r}")
    parts = guest["admission_parts_ns"]
    if (parts.keys() != set(elf_telegram.ADMISSION_FIELDS) or parts["grant_log"]
            or sum(counter(parts, key, 0) for key in parts) != guest["admission_ns"]["request"]):
        raise ValueError("inconsistent offline admission intervals")
    request, load = parts["request_log"], parts["load_log"]
    return dict(guest_request_log_ns=request, guest_load_log_ns=load,
                guest_request_load_log_ns=request + load)


def check_vectors(state, expected):
    """Require the actual guest XCR0 state, including on hosts without AVX2."""
    if (not isinstance(state, dict) or state.keys() != {"avx", "avx2", "xcr0"}
            or type(state["avx"]) is not bool or type(state["avx2"]) is not bool
            or (expected is not None and state["avx"] is not expected)
            or (state["avx2"] and not state["avx"])
            or counter(state, "xcr0", 0) != (7 if state["avx"] else 0)):
        raise ValueError(f"unexpected vector state {state!r}")


def quad_metrics(medium, guest, geometry, enabled):
    """Allow only the selected window size to differ across the four boots."""
    io = geometry.pop("ahci", None)
    if not io or ((io.get("quads", 0) > 0) != enabled
                  or (not enabled and not io["paired"])):
        raise ValueError("expected full quad or paired AHCI window")
    return body_metrics(medium, guest, io)


def shared_read_metrics(medium, guest, geometry, enabled):
    """Compare two live CPUs, a single helper and equal fully checked bytes."""
    if counter(guest, "online_cpus") != 2 or "parallel" in guest or "dma_verified_blocks" in guest:
        raise ValueError("expected two CPUs and the ordinary user scheduler")
    io = geometry.pop("ahci", None)
    if not io or io.get("quads", 0) or bool(io["paired"]) != enabled:
        raise ValueError("expected 512 KiB shared reads or 256 KiB control reads")
    body, _, _ = elf_telegram.profile_geometry()
    blocks = (body + 262143) // 262144
    proof = guest["verification"]
    early = counter(proof, "during_read")
    inline = counter(proof, "main_during_read") if enabled else 0
    main = counter(proof, "main")
    other = counter(proof, "offloaded")
    if (counter(proof, "workers") != 1 or counter(proof, "blocks") != blocks
            or main + other != blocks or not inline < early < blocks
            or inline >= main or early - inline > other
            or (not enabled and "main_during_read" in proof)):
        raise ValueError("inconsistent or missing helper and inline verification")
    expected = blocks - (blocks - 1) // 2 if enabled else blocks
    if counter(io, "commands") != expected:
        raise ValueError("unexpected DMA fallback")
    result = body_metrics(medium, guest, io)
    phase = guest["phases_ms"]
    transfer_ms = counter(phase, "to_volume")
    suffix_ms = counter(phase, "verify_and_mount", 0)
    mounted_ms = counter(guest, "mount_ms")
    if (transfer_ms + suffix_ms != mounted_ms or counter(guest, "first_frame_ms") < mounted_ms
            or guest["body_us"]["requests"] != expected
            or guest["body_us"]["work_calls"] != expected):
        raise ValueError("inconsistent cold read and mount counters")
    result.update(guest_checked_inline=inline, guest_checked_helper=early - inline,
                  guest_checked_after_read=blocks - early, guest_to_volume_ms=transfer_ms,
                  guest_verify_and_mount_ms=suffix_ms, guest_mount_ms=mounted_ms)
    return result


def body_metrics(medium, guest, io):
    """Report non-overlapping foreground costs, excluding concurrent helper time."""
    if medium.get("body_us") != guest.get("body_us") or "body_us" not in guest:
        raise ValueError("conflicting or absent AHCI timings")
    body = guest["body_us"]
    values = {k: counter(body, k, 0) for k in (
        "elapsed", "stream", "work", "receive", "transport", "between")}
    if (counter(body, "receive_calls") != io["commands"]
            or counter(body, "requests") > io["commands"]
            or counter(body, "work_calls", 0) > body["requests"]
            or (not body["work_calls"] and values["work"])
            or not values["elapsed"] or values["elapsed"] != values["stream"] + values["between"]
            or values["stream"] != values["work"] + values["receive"] + values["transport"]):
        raise ValueError("inconsistent AHCI timing counters")
    return dict(guest_ahci_commands=io["commands"], guest_ahci_paired=io["paired"],
                guest_ahci_quads=io.get("quads", 0),
                **{f"guest_body_{k}_us": v for k, v in values.items()})


def single_cpu_metrics(medium, guest, geometry):
    """Keep disk work, initial verification and host-visible intervals comparable."""
    if counter(guest, "online_cpus") != 1 or "verification" in guest or "parallel" in guest:
        raise ValueError("unexpected verification helper or CPU count")
    io = geometry.get("ahci")
    if not io or not io["paired"] or io.get("quads", 0):
        raise ValueError("expected identical paired reads")
    body = elf_telegram.profile_geometry()[0]
    full = (body - 1) // (256 << 10)
    if counter(guest, "dma_verified_blocks") != full:
        raise ValueError("expected complete DMA prefix before the tail")
    phase = guest["phases_ms"]
    volume = counter(phase, "to_volume")
    verify = counter(phase, "verify_and_mount", 0)
    mounted = counter(guest, "mount_ms")
    opened = counter(phase, "open_process", 0)
    if (volume + verify != mounted or mounted + opened + counter(phase, "run_until_frame")
            != counter(guest, "first_frame_ms")):
        raise ValueError("inconsistent launch intervals")
    result = body_metrics(medium, guest, io)
    result.update(guest_mount_ms=mounted, guest_open_process_ms=opened, guest_to_mapped_ms=mounted + opened,
                  guest_to_volume_ms=volume, guest_verify_and_mount_ms=verify)
    return result


def private_metrics(guest, enabled):
    """Keep measured write faults separate from restoring the last writer's access."""
    if ("private_fork" in guest) != enabled:
        raise ValueError("missing private fork contrast")
    pages = copies = promotes = 0
    if enabled:
        counts = guest["private_fork"]
        copies, promotes = elf_telegram.private_totals(counts)
        if not (counts["user_copy"] + counts["user_promote"]
                and counts["kernel_copy"] + counts["kernel_promote"]):
            raise ValueError("expected user and kernel private writes")
        pages = counts["pages"]
    return dict(guest_fork_deferred_pages=pages, guest_fork_copied_pages=copies,
                guest_fork_promoted_pages=promotes, guest_fork_copied_bytes=copies * 4096)


def submission_metrics(guest):
    """Separate CPU work through the first surface from the desktop scene wait."""
    submission = guest["submission_ns"]
    surface = counter(submission, "to_surface")
    waiting = counter(submission, "wait_scene")
    scene = counter(submission, "scene", 0)
    total = counter(submission, "total")
    if total != surface + waiting + scene or surface < counter(guest["admission_ns"], "request"):
        raise ValueError("invalid desktop submission intervals")
    return dict(guest_to_surface_ns=surface, guest_wait_scene_ns=waiting, guest_scene_ns=scene,
                guest_submission_ns=total)


def private_paired_metrics(report, guest, geometry):
    """Use the same paired AHCI stream and one verification helper in both kernels."""
    if report.get("first_click", {}).get("mode") != "standard":
        raise ValueError("expected the standard measured button press")
    stop = guest["stop"]
    if (any(counter(row, "batch_limit") != 128 for row in (guest, stop))
            or any(key in stop for key in ("private_fork", "pinned_rx_bytes", "parallel"))
            or any(row.get("leader_timers", {}).get("paired", 0)
                   for row in guest["runtime_us"]["by_wayland"].values())):
        raise ValueError("unexpected scheduling or mapping mode")
    # The read comparison normally removes AHCI from geometry because it
    # varies that field. Here all four transfers must remain identical.
    result = shared_read_metrics(report["launch_medium"], guest, geometry.copy(), True)
    phase = guest["phases_ms"]
    opened = counter(phase, "open_process", 0)
    mapped = guest["mount_ms"] + opened
    if mapped + counter(phase, "run_until_frame") != counter(guest, "first_frame_ms"):
        raise ValueError("inconsistent launch intervals")
    result.update(guest_open_process_ms=opened, guest_to_mapped_ms=mapped)
    result.update(submission_metrics(guest))
    return result


def parallel_metrics(guest, enabled):
    """A real overlap before the first surface is required on both test boots."""
    if counter(guest, "online_cpus") != 2:
        raise ValueError("two live CPUs are required")
    result = submission_metrics(guest)
    pairs = guest.get("parallel")
    if enabled:
        if not pairs:
            raise ValueError("missing native pair observations")
        elf_telegram.validate_pairs(pairs, guest, guest["stop"])
        counter(pairs["first"], "overlap")
    elif "parallel" in guest:
        raise ValueError("unexpected paired kernel on a control boot")
    for phase in ("first", "stop"):
        for field in elf_telegram.PAIR_KEYS:
            result[f"guest_pair_{phase}_{field}"] = pairs[phase][field] if enabled else 0
    return result


def primary_traffic(medium, guest, mode):
    """Check page demand against the reviewed x86-64 v4 file and independent sector totals."""
    combined = mode == "combined"
    direct = combined or mode == "direct"
    reused = direct or mode == "reuse"
    clustered = reused or mode == "cluster"
    data = clustered or mode == "readonly"
    if (medium.get("demand_primary") is not True or medium.get("demand_readonly", False) is not data
            or medium.get("demand_cluster", False) is not clustered
            or medium.get("demand_reuse", False) is not reused
            or medium.get("demand_window512", False) is not direct
            or medium.get("demand_borrow", False) is not direct
            or medium.get("primary_pages") != guest.get("primary_pages")
            or medium.get("primary_costs") != guest.get("primary_costs")):
        raise ValueError("mismatched primary paging experiment")
    snapshots = medium["primary_pages"]
    costs = medium["primary_costs"]
    phases = ("loading", "mapped", "first", "stop")
    if any(not isinstance(block, dict) or set(block) != set(phases) for block in (snapshots, costs)):
        raise ValueError("missing primary paging snapshot")
    fields = ("pages", "read_faults", "fetch_faults", "requested_bytes")
    if data:
        fields += ("readonly_pages", "readonly_faults")
    if combined:
        fields += ("readonly_distinct",)
    traffic = medium["phases"]
    base = 52_965_888 if data else 148_123_136
    if (traffic["loading"]["requested_bytes"] != base
            or traffic["mapped"]["requested_bytes"] != base + 262_656):
        raise ValueError("unexpected initial primary transfer")
    prior = (0,) * len(fields)
    previous_cost = None
    for phase in phases:
        row = snapshots[phase]
        peer = guest["primary_pages"][phase]
        if (not isinstance(row, dict) or set(row) != set(fields)
                or any(type(peer[k]) is not int for k in fields)):
            raise ValueError("invalid primary paging counters")
        values = tuple(counter(row, key, 0) for key in fields)
        pages, reads, fetches, issued = values[:4]
        if (any(n < before for n, before in zip(values, prior)) or issued % 512
                or issued > traffic[phase]["requested_bytes"] - base
                or (phase == "loading" and any(values))
                or (phase == "mapped" and values[:4] != (2, 0, 0, 262_656))
                or (phase in ("first", "stop") and (not fetches or pages < 2 + reads + fetches))):
            raise ValueError("inconsistent primary faults or transfers")
        if data:
            ro_pages, ro_faults = values[4:6]
            if combined:
                elf_telegram.check_readonly_coverage(ro_pages, values[6], prior[4], prior[6])
            if (ro_faults > min(ro_pages, reads) or (not combined and ro_pages > 23_427)
                    or (phase == "mapped" and ro_pages)
                    or (phase in ("first", "stop") and (not ro_faults or pages < ro_pages + 2 + fetches))):
                raise ValueError("inconsistent read-only faults")
        for stage in (costs[phase], guest["primary_costs"][phase]):
            elf_telegram.verify_costs(stage, previous_cost, row, traffic[phase]["requests"],
                                      traffic[phase]["requested_bytes"], clustered, reused,
                                      window=direct, visible=phase in ("first", "stop"), borrowed=direct,
                                      block=combined)
        previous_cost = costs[phase]
        prior = values
    if clustered and not costs["first"]["cluster"]["batches"]:
        raise ValueError("the first frame did not exercise page clustering")
    if direct:
        first = costs["first"]
        if (not first["borrow"]["pages"] or not first["window"]["released_blocks"]
                or costs["stop"]["window"] != first["window"]):
            raise ValueError("first frame must exercise direct publication and return excess buffers once")
    if reused and not costs["first"]["reuse"]["pages"]:
        raise ValueError("the first frame did not exercise reuse")
    return snapshots


def library_traffic(medium, guest, *, primary=None):
    """Check cumulative package reads independently of the QMP snapshots."""
    _, length, full = elf_telegram.profile_geometry()
    ordinary = ("usb", "ahci", "body_us", "first_bytes", "header_before_open",
                "verification", "dma_verified_blocks", "files", "mount_ms", "phases_ms")
    if (medium.get("device") != "p" or medium.get("mode") != "demand-libraries"
            or any(k in row for row in (medium, guest) for k in ordinary)
            or counter(medium, "file_bytes") != length or counter(medium, "full_transfer_bytes") != full):
        raise ValueError("mixed or invalid library transfer")

    phases = medium["phases"]
    names = ("inventory", "loading", "mapped", "first", "stop")
    if (not isinstance(phases, dict) or set(phases) != set(names)
            or phases != guest["library_reads"]):
        raise ValueError("missing or conflicting library read counters")
    combined = primary == "combined"
    prior = {}
    reads = done = requests = 0
    for phase in names:
        row = phases[phase]
        keys = {"packages_reads", "completed_bytes"}
        if combined:
            keys.add("extended")
        if phase != "inventory":
            keys.update(("requests", "requested_bytes"))
        if (not isinstance(row, dict) or row.keys() != keys
                or any(type(guest["library_reads"][phase][key]) is not int for key in keys)):
            raise ValueError("invalid library counter layout")
        calls = counter(row, "packages_reads")
        size = counter(row, "completed_bytes")
        delta = calls - reads
        if combined:
            counter(row, "extended")
            elf_telegram.verify_sector(phase, row, prior)
            prior = row
        limit = (256 << 10) + (512 if combined else 0)
        if size % 512 or not delta * 512 <= size - done <= delta * limit:
            raise ValueError("inconsistent library read size or packet count")
        if phase != "inventory":
            count = counter(row, "requests")
            n = count - requests
            if (not count <= calls <= count * 2 or counter(row, "requested_bytes") != size
                    or size > count * ((256 << 10) + 512)
                    or (requests and (not n <= delta <= n * 2 or size - done > n * ((256 << 10) + 512)))):
                raise ValueError("inconsistent library requests and completed sectors")
            requests = count
        reads, done = calls, size
    inventory, base, mapped, first, stop = (phases[p]["completed_bytes"] for p in names)
    before = counter(medium, "before_enter", 0)
    after = counter(medium, "after_read")
    metadata = counter(medium, "metadata_bytes", 0)
    after_inventory = counter(medium, "after_inventory")
    after_loading = counter(medium, "after_loading")
    if primary:
        primary_traffic(medium, guest, primary)
    elif (base < 279_234_536 or any(key in row for row in (medium, guest)
                                  for key in ("demand_primary", "demand_readonly", "primary_pages",
                                              "demand_cluster", "demand_reuse", "demand_window512",
                                              "demand_borrow", "primary_costs"))):
        raise ValueError("expected a fully loaded primary program")
    if (not 0 < inventory < base <= mapped < full or not mapped < first <= stop
            or before != counter(medium, "before_menu", 0) or before >= full
            or not before + inventory <= after_inventory <= after_loading <= after
            or after_loading < before + base
            or after - before != counter(medium, "read_bytes")
            or after - before - stop != metadata or metadata >= 8 << 20):
        raise ValueError("library transfer does not match the cold device observations")
    return mapped, first, stop


def library_metrics(report, enabled, cpus, *, primary=None, read_costs=False):
    """Compare the same launch milestones while allowing the read policy to change."""
    guest, medium = report["guest_timings"], report["launch_medium"]
    host = report["host_timings_ms"]
    stop = guest["stop"]
    if not primary and any(key in section for section in (medium, guest) for key in (
            "demand_primary", "demand_readonly", "demand_cluster", "demand_reuse", "demand_window512",
            "demand_borrow", "primary_pages", "primary_costs")):
        raise ValueError("unexpected primary paging counters")
    if (counter(guest, "online_cpus") != cpus or report.get("first_click", {}).get("mode") != "standard"
            or any(counter(row, "batch_limit") != 128 for row in (guest, stop))
            or any(key in row for row in (guest, stop)
                   for key in ("private_fork", "pinned_rx_bytes", "parallel"))
            or any(row.get("leader_timers", {}).get("paired", 0)
                   for row in guest["runtime_us"]["by_wayland"].values())):
        raise ValueError("unexpected library comparison CPU, scheduler or input mode")
    _, length, full = elf_telegram.profile_geometry()
    geometry = dict(device="p", file_bytes=length, full_transfer_bytes=full)
    shared = {}
    frame_ms = counter(guest, "first_frame_ms")
    if enabled:
        if "launch_to_volume" in host or "launch_to_first_transfer" in host:
            raise ValueError("full-volume markers in the library reader")
        mapped, first, final = library_traffic(medium, guest, primary=primary)
        mapped_ms = counter(guest, "library_mapped_ms")
        if mapped_ms >= frame_ms:
            raise ValueError("library mapping must precede the first client frame")
        geometry["initial"] = {k: medium["phases"][k] for k in ("inventory", "loading", "mapped")}
    else:
        if ("library_mapped_ms" in guest or any(k in medium for k in ("mode", "phases", "after_inventory",
                                                                       "after_loading", "full_transfer_bytes"))
                or "launch_to_inventory" in host or "launch_to_base_files" in host):
            raise ValueError("library reader markers in a full-volume control")
        control = transfer(medium, guest)
        # Revalidate the ordinary paired AHCI policy, including its helper on two CPUs.
        if cpus == 1:
            single_cpu_metrics(medium, guest, control)
        else:
            shared = shared_read_metrics(medium, guest, control.copy(), True)
        mapped_ms = counter(guest, "mount_ms") + counter(guest["phases_ms"], "open_process", 0)
        if mapped_ms + counter(guest["phases_ms"], "run_until_frame") != frame_ms:
            raise ValueError("inconsistent control mapping interval")
        geometry["initial"] = control
        mapped = first = final = full
    metrics = dict(guest_file_to_mapped_bytes=mapped, guest_file_to_first_frame_bytes=first,
                   guest_file_to_stop_bytes=final, guest_file_after_mapping_bytes=final - mapped,
                   guest_file_after_first_frame_bytes=final - first, guest_to_mapped_ms=mapped_ms,
                   guest_run_until_frame_ms=frame_ms - mapped_ms, guest_first_frame_ms=frame_ms,
                   host_launch_to_mapped_ms=host["launch_to_mapped"],
                   host_launch_to_frame_ms=host["launch_to_frame"])
    if read_costs:
        metrics.update(shared)
    metrics.update(submission_metrics(guest))
    return geometry, metrics


def sample(report, enabled, *, batch=False, serial=False, vectors=False, budget=False, quad=False,
           parallel=False, shared_read=False, private_fork=False, pinned_rx=False, batch_turn=False,
           private_paired=False, demand_libraries=False, cpus=None, paging=None, demand_stack=False,
           paired_buffer=False):
    if paging is not None:
        if paging not in ("primary", "readonly", "cluster", "reuse", "direct", "combined") or demand_libraries:
            raise ValueError("select one primary paging experiment")
        demand_libraries = True
    full_reader = demand_stack or paired_buffer
    if sum((batch, serial, vectors, budget, quad, parallel, shared_read,
            private_fork, pinned_rx, batch_turn, private_paired, demand_libraries, demand_stack, paired_buffer)) > 1:
        raise ValueError("select one comparison")
    if paired_buffer and cpus != 2:
        raise ValueError("paired buffers require --cpus 2 and one verifier")
    if demand_libraries or full_reader:
        if type(cpus) is not int or cpus not in (1, 2):
            raise ValueError("the cold comparison requires --cpus 1 or 2")
    elif cpus is not None:
        raise ValueError("--cpus only applies to cold comparisons")
    single = private_fork or pinned_rx or batch_turn
    two_cpus = parallel or shared_read or private_paired or cpus == 2
    combined = enabled and paging == "combined"
    if any(report["launch_medium"].get(key, False) is not combined for key in ("demand_sector", "demand_block")):
        raise ValueError("unexpected sector or publication policy")
    cold = cold_launch(report, parallel=two_cpus, demand=demand_libraries and enabled)
    guest = report["guest_timings"]
    stop = guest["stop"]
    phases = guest["runtime_us"]["by_wayland"]
    cfg = phases["configure"]
    leader = counter(guest, "leader_turns", 0)
    timers = counter(guest, "timers")
    cfg_timers = counter(cfg, "timers")
    # Only the rotation control disables leader extensions.
    ordinary_leader = batch or serial or vectors or budget or quad or single or demand_libraries or full_reader
    if ((not two_cpus and (leader > 0) != (enabled or ordinary_leader))
            or leader != counter(stop, "leader_turns", 0)
            or leader > min(512, cfg_timers) or cfg_timers > timers):
        raise ValueError("unexpected leader turns or timer counts")
    if (counter(guest, "frames") != 1 or counter(stop, "frames") < 2
            or counter(stop, "releases") < 4 or counter(stop, "timers") < timers
            or counter(stop, "elapsed_ms") < counter(guest, "first_frame_ms")
            or any(counter(row, key, 0) for row in (guest, stop)
                   for key in ("enosys", "protocol_errors"))):
        raise ValueError("incomplete or failed launch and shutdown")
    waits = cfg["worker_wait_us"]
    queued = counter(waits, "queued", 0 if two_cpus else 1)
    queued_full = counter(cfg, "queued_full_us", 0)
    main = counter(cfg, "main_us")
    ready = counter(cfg, "main_with_ready_peer_us", 0 if two_cpus else 1)
    if queued_full > queued or ready > main:
        raise ValueError("inconsistent preconfigure queue times")
    metrics = dict(
        host_launch_to_visible_ms=cold["visible_ms"],
        host_launch_to_stable_controls_ms=cold["stable_controls_ms"],
        host_launch_to_input_repaint_ms=cold["responded_ms"],
        host_launch_to_login_ms=cold["login_ms"],
        guest_admission_ns=counter(guest["admission_ns"], "request"),
        guest_configure_enter_us=counter(cfg, "enter_us"),
        guest_configure_main_us=main,
        guest_configure_worker_wait_queued_us=queued,
        guest_configure_queued_full_us=queued_full,
        guest_configure_worker_wait_futex_us=counter(waits, "futex", 0),
        guest_configure_worker_wait_poll_us=counter(waits, "poll", 0),
        guest_configure_main_with_ready_peer_us=ready,
        guest_snapshot_enter_us=counter(phases["snapshot"], "enter_us", 0),
        guest_configure_timers=cfg_timers, guest_timers=timers,
        guest_turns=counter(guest["native_launch_us"], "turns"), guest_leader_turns=leader)
    if full_reader:
        # Apply every ordinary-reader check to both sides, including DMA
        # integrity and matched AHCI worker policy for this CPU count.
        geometry, full = library_metrics(report, False, cpus, read_costs=paired_buffer)
        metrics.update(full)
        # A shorter launch can hide a longer wait for a page on the
        # first interaction. Keep all three intervals on both cold arms.
        host = report["host_timings_ms"]
        metrics.update(host_press_to_repaint_ms=host["press_to_repaint"],
                       host_release_to_repaint_ms=host["release_to_repaint"],
                       host_release_to_login_ms=host["release_to_login"])
        metrics["guest_open_process_ms"] = counter(guest["phases_ms"], "open_process", 0)
    elif demand_libraries:
        geometry, library = library_metrics(report, enabled, cpus,
                                            primary=paging if enabled else None)
        metrics.update(library)
    else:
        metrics["guest_run_until_frame_ms"] = counter(guest["phases_ms"], "run_until_frame")
        geometry = transfer(report["launch_medium"], guest)
    # Earlier rotation reports predate the handoff counter.
    if (two_cpus or ordinary_leader or "batch_handoffs" in guest or "batch_handoffs" in stop
            or "batch_limit" in guest or "batch_limit" in stop):
        limit = (256 if enabled else 128) if budget else None
        observed = counter(guest, "batch_handoffs", 0)
        # A control with no completed handoffs is valid in this comparison.
        expected = (observed > 0 if two_cpus or batch_turn or demand_libraries or full_reader
                    else serial or vectors or budget or quad or single or (batch and enabled))
        metrics["guest_batch_handoffs"] = batch_handoffs(guest, cfg, expected, limit)
    if batch_turn:
        metrics["guest_batch_turns"] = batch_turns(guest, enabled, leader, metrics["guest_batch_handoffs"])
        metrics.update(submission_metrics(guest))
    elif "batch_turns" in guest or "batch_turns" in stop:
        raise ValueError("unexpected third leader interval profile")
    if full_reader:
        check_vectors(guest["vectors"], False)
    elif vectors or private_paired or demand_libraries or "vectors" in guest:
        check_vectors(guest["vectors"], enabled if vectors else None)
    if serial:
        metrics.update(serial_logs(guest, "kvm-out" if enabled else "rep"))
    if vectors or budget or quad or two_cpus or single or demand_libraries or full_reader:
        metrics.update(serial_logs(guest))
    if parallel:
        metrics.update(parallel_metrics(guest, enabled))
    if quad:
        metrics.update(quad_metrics(report["launch_medium"], guest, geometry, enabled))
    if shared_read:
        metrics.update(shared_read_metrics(report["launch_medium"], guest, geometry, enabled))
    if single:
        metrics.update(single_cpu_metrics(report["launch_medium"], guest, geometry))
    if private_paired:
        metrics.update(private_paired_metrics(report, guest, geometry))
    if private_fork or private_paired:
        metrics.update(private_metrics(guest, enabled))
        if private_paired:
            for field in ("user_copy", "user_promote", "kernel_copy", "kernel_promote"):
                metrics[f"guest_fork_{field}_pages"] = guest["private_fork"][field] if enabled else 0
    elif "private_fork" in guest:
        raise ValueError("unexpected private fork in another comparison")
    if ("pinned_rx_bytes" in guest) != (pinned_rx and enabled):
        raise ValueError("unexpected pinned code or missing cold RX contrast")
    if pinned_rx:
        # v4 inventory: only full interior groups of the main executable are eligible.
        size = counter(guest, "pinned_rx_bytes") if enabled else 0
        if enabled and size != 77 * (2 << 20):
            raise ValueError("incomplete pinned executable")
        metrics["guest_pinned_rx_bytes"] = size
    return geometry, metrics


def validate_reader_boot(log, report, demand):
    """Bind the result to this one cold boot. Never return or echo the serial log."""
    cpus = report["cpus"]
    topology = f"Orbita OS: smp AP bring-up started_cpus={cpus} firmware_aps={cpus - 1}"
    forbidden = ("PANIC:", "Exception Type", "linux: Telegram idle ",
                 "linux: Telegram prepared in dock", "linux: Telegram left standby",
                 "linux: Telegram sparse tlb ", "linux: Telegram paired buffers",
                 "linux: Telegram initial stack ")
    if (log.count("UEFI entry reached") != 1 or log.count("Orbita OS: smp AP bring-up ") != 1
            or "Orbita OS: UEFI entry reached" not in log.splitlines() or topology not in log.splitlines()
            or log.count("desktop job telegram exit=") != 1 or any(tag in log for tag in forbidden)):
        raise ValueError("expected one cold boot with the selected CPU count and reader")
    medium = report["launch_medium"].copy() if demand else None
    try:
        observed = elf_telegram.native_measurements(log, True, True, demand_medium=medium)
    except (KeyError, TypeError, AttributeError, IndexError, OverflowError, ValueError):
        raise ValueError("failed to verify the cold launch serial counters") from None
    guest = report["guest_timings"]
    check_vectors(guest["vectors"], False)
    if (json.dumps(observed, sort_keys=True, allow_nan=False) != json.dumps(guest, sort_keys=True, allow_nan=False)
            or (demand and medium != report["launch_medium"])):
        raise ValueError("cold launch report and serial counters disagree")


def check_direct_control(initial):
    """Same verified ranges. Only the old reader needs one extra command per split tail."""
    for phase in ("inventory", "loading", "mapped"):
        split, joined = (initial[arm][phase] for arm in ("baseline", "enabled"))
        if (split["completed_bytes"] != joined["completed_bytes"]
                or split.get("requests") != joined.get("requests")
                or split["packages_reads"] != joined["packages_reads"] + joined["extended"]):
            raise ValueError("different initial transfers or split tail counts for the direct control")


def compare(root, *, batch=False, serial=False, vectors=False, budget=False, quad=False,
            parallel=False, shared_read=False, private_fork=False, pinned_rx=False, batch_turn=False,
            private_paired=False, demand_libraries=False, cpus=None, paging=None, demand_stack=False,
            paired_buffer=False, stack_policy=None):
    if stack_policy is not None:
        if demand_stack or stack_policy not in telegram_stack.POLICIES:
            raise ValueError("select one stack policy")
        demand_stack = True
    full_reader = demand_stack or paired_buffer
    direct_control = paging == "combined-direct"
    combined = direct_control or paging == "combined"
    tlb_limit = {"sparse-invlpg": 16, "sparse-invlpg4": 4}.get(paging)
    tlb = {}
    serial_logs_seen = set()
    two_cpus = parallel or shared_read or private_paired or cpus == 2
    library_series = demand_libraries or paging is not None
    same_serial = (vectors or budget or quad or two_cpus or private_fork or pinned_rx or batch_turn
                   or library_series or full_reader)
    initial = {}
    runs, reports = {}, []
    geometry = None
    for name in BOOTS:
        paths = list((root / name).glob("telegram-desktop-*/result.json"))
        if len(paths) != 1:
            raise ValueError(f"{name}: expected one result.json, found {len(paths)}")
        try:
            report = json.loads(paths[0].read_text(encoding="utf-8"))
            if report in reports:
                raise ValueError("duplicate boot report")
            # In a TLB comparison every boot must prove the full direct
            # reader contract, including authenticated reuse and borrowing.
            direct = tlb_limit is not None
            active = direct or direct_control or name in ENABLED
            mode = "combined" if combined else paging
            if direct or (direct_control and name not in ENABLED):
                mode = "direct"
            current, runs[name] = sample(report, active, batch=batch, serial=serial,
                                         vectors=vectors, budget=budget, quad=quad,
                                         parallel=parallel, shared_read=shared_read,
                                         private_fork=private_fork, pinned_rx=pinned_rx, batch_turn=batch_turn,
                                         private_paired=private_paired, demand_libraries=demand_libraries,
                                         cpus=cpus, paging=mode,
                                         demand_stack=demand_stack, paired_buffer=paired_buffer)
            if direct or full_reader or combined:
                log = paths[0].with_name("serial.log").read_text(encoding="utf-8", errors="replace")
                if log in serial_logs_seen:
                    kind = "initial stack" if demand_stack else "sparse TLB"
                    if paired_buffer:
                        kind = "paired buffer"
                    if combined:
                        kind = "combined reader"
                    raise ValueError(f"duplicate {kind} serial log")
                serial_logs_seen.add(log)
            if combined:
                validate_reader_boot(log, report, active)
                host = report["host_timings_ms"]
                runs[name].update(host_press_to_repaint_ms=host["press_to_repaint"],
                                  host_release_to_repaint_ms=host["release_to_repaint"])
            if full_reader:
                paired = (report["launch_medium"], elf_telegram.profile_geometry()[0]) if paired_buffer else None
                runs[name].update(telegram_stack.full_boot(
                    log, report["guest_timings"], cpus, name in ENABLED,
                    runs[name]["guest_to_mapped_ms"], paired=paired, policy=stack_policy))
            if direct:
                tlb[name] = telegram_tlb.snapshots(log, report["guest_timings"], cpus,
                                                   tlb_limit if name in ENABLED else 0)
                for field in ("calls", "pages", "cr3", "invlpg", "ns"):
                    runs[name][f"guest_tlb_{field}"] = tlb[name]["first"][field]
            if library_series or full_reader:
                arm = "enabled" if name in ENABLED else "baseline"
                transfer_start = current.pop("initial")
                if initial.setdefault(arm, transfer_start) != transfer_start:
                    raise ValueError("different initial transfers for the same kernel")
                if any(report["guest_timings"] == old["guest_timings"]
                       and report["host_timings_ms"] == old["host_timings_ms"] for old in reports):
                    raise ValueError("duplicate boot measurements")
            if reports:
                if reports[0].get("first_click", {}).get("mode") != report.get("first_click", {}).get("mode"):
                    raise ValueError("different first click modes")
                first, guest = reports[0]["guest_timings"], report["guest_timings"]
                # The two library policies have different, independently
                # checked marker sets but must use the same admission format.
                if ((not library_series and reports[0]["checks"] != report["checks"])
                        or first.get("admission_format") != guest.get("admission_format")):
                    raise ValueError("different launcher record formats")
                if same_serial and first["serial_mode"] != guest["serial_mode"]:
                    raise ValueError("different serial modes")
                if (not vectors or name in ENABLED) and first.get("vectors") != guest.get("vectors"):
                    raise ValueError("different vector modes")
            if runs[name].keys() != runs["measure"].keys():
                raise ValueError("inconsistent handoff instrumentation")
            if geometry is not None and current != geometry:
                raise ValueError("different package or AHCI geometry")
            geometry = current
            reports.append(report)
        except (KeyError, TypeError, AttributeError, OverflowError, ValueError) as exc:
            raise ValueError(f"{name}: {exc}") from exc

    def averages(names):
        return {key: round(mean(runs[n][key] for n in names), 4) for key in runs["measure"]}

    enabled, baseline = averages(ENABLED), averages(("baseline1", "baseline2"))
    delta = {key: round(enabled[key] - baseline[key], 4) for key in enabled}
    comparison = "vectors" if vectors else "serial" if serial else "batch" if batch else "rotation"
    if batch_turn:
        comparison = "batch_turn"
    if budget:
        comparison = "worker_budget"
    if quad:
        comparison = "ahci_quad"
    if parallel:
        comparison = "parallel_quantum"
    if shared_read:
        comparison = "ahci_shared_read"
    if private_fork:
        comparison = "private_fork"
    if pinned_rx:
        comparison = "pinned_rx"
    if private_paired:
        comparison = "private_paired"
    if library_series:
        comparison = "demand_" + (paging or "libraries").replace("-", "_")
    if direct_control:
        check_direct_control(initial)
    if full_reader:
        if initial["enabled"] != initial["baseline"]:
            raise ValueError("different initial transfers in full reader builds")
        comparison = "paired_buffer" if paired_buffer else "demand_stack"
        if stack_policy:
            comparison = stack_policy.replace("-", "_")
    if tlb:
        if initial["enabled"] != initial["baseline"]:
            raise ValueError("different initial transfers in sparse TLB builds")
        comparison = paging.replace("-", "_")
    frames = {name: r.get(frame_timing.KEY, {}).get("events") for name, r in zip(BOOTS, reports, strict=True)}
    result = dict(comparison=comparison, accelerator="kvm", cpus=2 if two_cpus else 1, memory_mib=3072,
                  launch_medium=geometry, runs=runs,
                  mean_enabled=enabled, mean_baseline=baseline, mean_enabled_minus_baseline=delta,
                  **frame_timing.comparison(frames))
    if tlb:
        result["sparse_tlb"] = tlb
        result["first_tlb_costs"] = {
            arm: telegram_tlb.costs([tlb[k] for k in BOOTS if (k in ENABLED) == on])
            for arm, on in (("enabled", True), ("baseline", False))}
    if serial or same_serial:
        result["serial_modes"] = {name: r["guest_timings"]["serial_mode"] for name, r in zip(BOOTS, reports)}
    if library_series or full_reader:
        result["initial_transfers"] = initial
        if combined:
            result["reader_phases"] = {name: r["launch_medium"]["phases"]
                                       for name, r in zip(BOOTS, reports) if direct_control or name in ENABLED}
        if paging:
            result["primary_costs"] = {name: r["guest_timings"]["primary_costs"]
                                       for name, r in zip(BOOTS, reports) if tlb or direct_control or name in ENABLED}
            result["primary_snapshots"] = {name: r["guest_timings"]["primary_pages"]
                                           for name, r in zip(BOOTS, reports) if tlb or direct_control or name in ENABLED}
        # QMP is sampled at different endpoints for these two readers.
        # Retain the raw observations per boot, never subtract unlike windows.
        result["device_reads"] = {
            name: dict(through="stop" if tlb or direct_control or (library_series and name in ENABLED) else "volume",
                       read_bytes=r["launch_medium"]["read_bytes"],
                       metadata_bytes=r["launch_medium"]["metadata_bytes"])
            for name, r in zip(BOOTS, reports)}
    if vectors or private_paired or library_series or full_reader:
        result["vector_modes"] = {name: r["guest_timings"]["vectors"] for name, r in zip(BOOTS, reports)}
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", metavar="ROOT", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--batch", action="store_true",
                      help="compare worker handoffs with leader extensions in both kernels")
    mode.add_argument("--batch-turn", action="store_true",
                      help="compare one additional leader interval after a full worker handoff")
    mode.add_argument("--budget", action="store_true",
                      help="compare 256 vs 128 worker handoffs with the same leader policy")
    mode.add_argument("--parallel", action="store_true",
                      help="compare sibling execution on two CPUs with the serial scheduler on the same CPUs")
    mode.add_argument("--shared-read", action="store_true",
                      help="compare paired vs single AHCI reads with one helper on both boots")
    mode.add_argument("--private-fork", action="store_true",
                      help="compare copy-on-write with eager anonymous copies on one CPU")
    mode.add_argument("--private-paired", action="store_true",
                      help="compare private fork on two CPUs with identical paired reads and verification")
    mode.add_argument("--paired-buffer", action="store_true",
                      help="compare verified paired DMA ownership on two-CPU full-volume boots")
    mode.add_argument("--demand-stack", action="store_true",
                      help="compare fresh private startup stacks on identical full-volume reader boots")
    for policy in telegram_stack.POLICIES:
        mode.add_argument("--" + policy, dest="stack_policy", action="store_const", const=policy,
                          help=f"compare {policy} with identical deferred initial stacks and full readers")
    mode.add_argument("--sparse-invlpg", dest="paging", action="store_const", const="sparse-invlpg",
                      help="compare fresh sparse INVLPG through 16 pages with CR3 on direct boots")
    mode.add_argument("--sparse-invlpg4", dest="paging", action="store_const", const="sparse-invlpg4",
                      help="compare fresh sparse INVLPG through 4 pages with CR3 on direct boots")
    mode.add_argument("--demand-combined", dest="paging", action="store_const", const="combined",
                      help="compare the full reader with 513-sector reads and verified block publication")
    mode.add_argument("--demand-combined-direct", dest="paging", action="store_const", const="combined-direct",
                      help="compare direct with 513-sector reads and verified block publication")
    mode.add_argument("--demand-direct", dest="paging", action="store_const", const="direct",
                      help="compare the combined borrowed, trimmed and reused reader to full verification")
    mode.add_argument("--demand-reuse", dest="paging", action="store_const", const="reuse",
                      help="compare shared immutable leaves to full verification")
    mode.add_argument("--demand-cluster", dest="paging", action="store_const", const="cluster",
                      help="compare page clustering to full verification")
    mode.add_argument("--demand-primary", dest="paging", action="store_const", const="primary",
                      help="compare executable demand to full verification")
    mode.add_argument("--demand-readonly", dest="paging", action="store_const", const="readonly",
                      help="compare executable and immutable data demand to full verification")
    mode.add_argument("--demand-libraries", action="store_true",
                      help="compare the checked library reader with full-volume AHCI reads")
    parser.add_argument("--cpus", type=int, choices=(1, 2),
                        help="expected CPU count for all four cold boots")
    mode.add_argument("--pinned-rx", action="store_true",
                      help="compare verified executable mappings with copying on one CPU")
    mode.add_argument("--quad", action="store_true",
                      help="compare 1 MiB and 512 KiB AHCI windows on the same cold profile")
    mode.add_argument("--serial", action="store_true",
                      help="compare KVM serial output with REP while both scheduling policies stay enabled")
    mode.add_argument("--vectors", action="store_true",
                      help="compare AVX with SSE with the same scheduling and serial policies")
    args = parser.parse_args()
    try:
        result = compare(args.root, batch=args.batch, serial=args.serial, vectors=args.vectors,
                         budget=args.budget, quad=args.quad, parallel=args.parallel, shared_read=args.shared_read,
                         private_fork=args.private_fork, pinned_rx=args.pinned_rx, batch_turn=args.batch_turn,
                         private_paired=args.private_paired, demand_libraries=args.demand_libraries,
                         cpus=args.cpus, paging=args.paging, demand_stack=args.demand_stack,
                         paired_buffer=args.paired_buffer, stack_policy=args.stack_policy)
        payload = json.dumps(result, allow_nan=False, separators=(",", ":"))
        print("TELEGRAM_PAIR_JSON", payload)
    except (OSError, ValueError) as error:
        parser.error(str(error))
