#!/usr/bin/env python3
"""Compare cold consent-to-window latency on the two isolated USB kernels.

Each run receives a fresh disk, firmware and local TCP endpoint. Reject an
unverifiable control, stale input, nonidentical layout or inherited grant.
"""
from argparse import Namespace
from hashlib import sha256
import json
from pathlib import Path
from statistics import median

import desktop_files_tcp as tcp
import desktop_tcp_reads as reads
import desktop_usb_index as layout
import desktop_usb_pairs as cases
import frame_timing

CLIENT, BUILD = tcp.CLIENT, tcp.BUILD
POLICIES = ("release", "pair")
OVERLAP = ("pair", "work")
RETENTION = ("pair", "hold")
REUSE = ("pair", "reuse")
PAGES = ("pair", "pages")
VERIFIED = ("pair", "verified")
CPU_SMP = ("pair", "cpu")
QUAD_SMP = ("pair", "quad")
QUAD_CPU = ("quad", "quadcpu")
CACHE = ("quad", "cache")
WIDE = ("cache", "wide")
BALANCE = ("cache", "balance")
ARCHIVE = ("cache", "archive")
REOPEN = ("cache", "reopen")
RECENT = ("cache", "recent")
SLICES = ("recent", "slices")
SEALED = ("recent", "sealed")
SHARED = ("sealed", "shared")
VOLUME = ("sealed", "volume")
VERIFIED_PAIRS = (SHARED, VOLUME)
TRACED_PROMPT = (REOPEN, RECENT, SLICES)
PROMPT = (*TRACED_PROMPT, SEALED, *VERIFIED_PAIRS)
MEMORY = ("cache", "memory")
BURST = ("cache", "burst")
QUAD_WORK = ("cache", "quadwork")
PROGRESS = ("cache", "progress")
SCSI = (QUAD_SMP, QUAD_CPU, CACHE, WIDE, BALANCE, PROGRESS, *TRACED_PROMPT, ARCHIVE, VOLUME, MEMORY, BURST, QUAD_WORK)
SMP = (CPU_SMP, *SCSI, SEALED, SHARED)
RETAIN = ("pages", "retain")
DISPATCH = ("pages", "dispatch")
METERED = (RETAIN, DISPATCH)
PAGED = frozenset(p for comparison in METERED for p in comparison) | {"verified", *SHARED, *VOLUME}
COMPARISONS = (POLICIES, OVERLAP, RETENTION, REUSE, PAGES, VERIFIED, *SMP, *METERED)
RANKS = ("first", "second", "third")
FRAMES = ("action_to_welcome", "start_release_to_form")
SOCKET = ("action_to_first_syn_ns", "action_to_first_payload_ns")


def processor_count(policies):
    # Both sides must use identical firmware topology, including denials.
    return 2 if policies in SMP else 1


def schedule(policies=POLICIES):
    if policies not in COMPARISONS:
        raise ValueError("unknown comparison")
    # One cancellation and ordinary cold launch per EFI. Then AB, BA, AB.
    # Every consent is followed by a distinct ordinary reopen in that boot.
    for rank in ("cancel", *RANKS):
        for policy in reversed(policies) if rank == "second" else policies:
            yield rank + "-" + policy, policy, rank != "cancel"


def images(paths, policies=POLICIES):
    if policies not in COMPARISONS or set(paths) != set(policies):
        raise ValueError("mismatched comparison images")
    result = {p: sha256(paths[p].read_bytes()).hexdigest() for p in policies}
    if len(set(result.values())) != 2:
        raise ValueError("identical kernel comparison")
    return result


def archive_plan(policies, policy):
    """Return the authenticated byte count and maximum command in sectors."""
    if policies in (ARCHIVE, VOLUME):
        return CLIENT["SYSTEM"][0], 512 if policy == policies[1] else 128
    return None


def boot(options, efi, expected, sample, online, *, paged=False, cpus=1, scsi=False, archive=None, prompt=False):
    """Bind a single verified image to one sample in a new output directory."""
    cases.topology(cpus)
    loaded = {}

    def disk(path):
        if loaded:
            raise ValueError("multiple disks for one sample")
        files = BUILD["build"](path, efi, options.system, None, [options.program],
                               first=layout.inputs(CLIENT))["files"]
        layout.check_files(CLIENT, files, BUILD["LOADER"], False)
        if files[BUILD["LOADER"]]["sha256"] != expected:
            raise ValueError("different EFI bytes on FAT")
        loaded.update(files)

    def exercise(qmp, out, root, verifier, *, counters):
        if not loaded:
            raise ValueError("unverified disk")
        tcp.exercise(qmp, out, root, verifier, online=online, efi=expected, counters=counters,
                     sample=sample, paged=paged, cpus=cpus, **({"scsi": True} if scsi else {}),
                     **({"archive": archive} if archive else {}), **({"prompt": True} if prompt else {}))

    args = Namespace(**(vars(options) | dict(efi=efi, pkg=disk, out=options.out / sample)))
    tcp.run(args, exercise, cpus=cpus, memory_mib=3072, network=False, usb_boot=True, usb_tcp=True,
            **({"usb_tcp_reads": True} if scsi else {}))


def positive(value):
    return type(value) is int and 0 < value < 1 << 63


def checked_run(row, allowed, *, paged=False):
    if (not positive(row["pid"]) or row["network"] is not allowed
            or row["action"] != ("allow_once" if allowed else "double_click")
            or not positive(row["read_operations"]) or not positive(row["read_bytes"])
            or row["read_bytes"] % 512 or row["read_operations"] > row["read_bytes"] // 512
            or set(row["host_observed_ns"]) != set(FRAMES)
            or not frame_timing.checked(row, FRAMES)):
        raise ValueError("invalid Files launch or time receipt")
    peer = row["tcp"]
    if allowed:
        minimum = CLIENT["SYSTEM"][0] + (4096 if paged else CLIENT["PROGRAM"][0])
        if (row["read_bytes"] < minimum
                or type(peer) is not dict
                or any(not positive(peer[k]) for k in (*SOCKET, "received_bytes", "connected"))
                or peer[SOCKET[0]] > peer[SOCKET[1]]):
            raise ValueError("missing cold verification, TCP connection or payload")
    elif peer is not None:
        raise ValueError("unexpected offline traffic")


def checked(report, expected, sample, online, *, paged=False, cpus=1):
    if (report.get("verification", "full") != ("on_read" if paged else "full")
            or report["sample"] != sample or report["efi_sha256"] != expected
            or report["sha256"] != CLIENT["PROGRAM"][1] or report["program"] != CLIENT["MAIN"]
            or report["external_forwarding"] is not False or report["peer"] != "isolated Ethernet"
            or any(type(report[k]) is not int or report[k] != value for k, value in
                   (("device_writes", 0), ("network_approvals", int(online)), ("cancelled", int(not online))))):
        raise ValueError("mismatched identity or consent")
    cases.check_evidence(report["topology"], cpus)
    fat = layout.checked(report["common_fat"], CLIENT)
    runs = report["runs"]
    if len(runs) != 1 + int(online):
        raise ValueError("wrong number of owners")
    checked_run(runs[0], online, paged=paged)
    if not online:
        return fat, None
    first, second = runs
    checked_run(second, False)
    if first["pid"] == second["pid"]:
        raise ValueError("missing new owner after close")
    values = {**first["host_observed_ns"], **{k: first["tcp"][k] for k in SOCKET},
              "read_bytes": first["read_bytes"], "read_operations": first["read_operations"]}
    return fat, values


def guest_times(row):
    """Validate cumulative and interval clocks before taking any medians."""
    values = row["guest_window_ms"]
    keys = ("prepare_to_load", "load_to_window", "prepare_to_window")
    if (type(values) is not dict or set(values) != set(keys)
            or any(type(v) is not int or not 0 <= v < 10**19 for v in values.values())
            or values[keys[0]] + values[keys[1]] != values[keys[2]]):
        raise ValueError("invalid guest window times")
    return {"guest_" + key + "_ms": values[key] for key in keys}


def page_counters(row, *, cold):
    counts = row.get("page_meter")
    if (type(counts) is not dict or set(counts) != set(tcp.PAGE_FIELDS)
            or any(type(n) is not int or not 0 <= n < 1 << 63 for n in counts.values())
            or not counts["batches"] <= counts["bytes"] <= counts["batches"] * (128 << 10)
            or not counts["bytes"] and (cold or any(counts.values()))):
        raise ValueError("invalid page measurement")
    return {"page_" + key: counts[key] for key in tcp.PAGE_FIELDS}


def retained_counters(row, policy, previous):
    # A release after the first frame and before the next launch must
    # account for bytes held across the two process lifetimes.
    held = row.get("retention")
    if (type(held) is not dict or set(held) != set(tcp.HELD_FIELDS)
            or any(type(n) is not int or not 0 <= n < 1 << 63 for n in held.values())
            or policy != "retain" and any(held.values())):
        raise ValueError("invalid retention measurement")
    remaining = previous + held["stored"] - held["pressure"] - held["expired"]
    if not 0 <= remaining <= 128 << 20:
        raise ValueError("unbalanced retention measurement")
    return {"held_" + k: held[k] for k in tcp.HELD_FIELDS} | {"held_resident": remaining}


def work_counters(row, start):
    """Keep device wait and syscall rankings separate from disjoint CPU intervals."""
    work = tcp.work
    counters = work.check(row.get("guest_work"), start)
    result = {key: counters[key] for key in (*work.TIMES, *work.IO, "forks")}
    result["unattributed_us"] = start["active_us"] - sum(counters[k] for k in work.TIMES)
    return result


def retained_pair(runs, online):
    """Keep cache hits and misses visible, including a skipped low-memory offer."""
    if len(runs) != (2 if online else 1):
        raise ValueError("unexpected cache samples")
    for index, row in enumerate(runs):
        cache = row.get("program_cache")
        if (not isinstance(cache, dict) or set(cache) != set(tcp.REOPEN_FIELDS)
                or any(type(v) is not int or v < 0 for v in cache.values())
                or cache["network"] != int(online and index == 0)
                or not cache["bound"] <= cache["matched"] <= 1
                or cache["bytes"] > 128 << 20 or cache["free_mib"] > 3072
                or cache["bound"] and cache["free_mib"] < 192
                or cache["matched"] and not cache["bytes"]
                or cache["network"] and bool(cache["bytes"]) != bool(cache["matched"])
                or not online and cache["bytes"]):
            raise ValueError("invalid cache state")
    if not online:
        return {}
    offer, use = (row["program_cache"] for row in runs)
    if use["bytes"] and (not offer["bound"] or offer["bytes"] != use["bytes"]):
        raise ValueError("unrelated cache use")
    return dict(retained_bytes=offer["bytes"] if offer["bound"] else 0,
                reused_bytes=use["bytes"] if use["bound"] else 0,
                reuse_bound=use["bound"], reopen_free_mib=use["free_mib"])


def summary(root, hashes, policies=POLICIES, *, scsi=False, activity=False, prompt=False, stages=False):
    if policies == VOLUME and not scsi:
        raise ValueError("volume comparison requires both command traces")
    if stages and policies not in VERIFIED_PAIRS:
        raise ValueError("stage timing requires both verified readers")
    if policies in (SEALED, *VERIFIED_PAIRS) and not prompt:
        raise ValueError("sealed comparison requires a prompt reopen on both sides")
    if prompt and policies not in PROMPT:
        raise ValueError("prompt reopen requires matched cache and reopen kernels")
    if activity and policies != BURST and not (policies in VERIFIED_PAIRS and stages):
        raise ValueError("activity requires burst profiles or both verified stage profiles")
    if scsi and policies not in SCSI:
        raise ValueError("unexpected command comparison")
    if len(set(hashes.values())) != 2 or set(hashes) != set(policies):
        raise ValueError("missing distinct kernel pair")
    cpus = processor_count(policies)
    samples, fat = {}, None
    has_retention = has_guest_times = None
    for sample, policy, online in schedule(policies):
        report = json.loads((root / sample / "results.json").read_text())
        actual, values = checked(report, hashes[policy], sample, online, paged=policy in PAGED, cpus=cpus)
        first = report["runs"][0]
        if policies in (SEALED, *VERIFIED_PAIRS):
            # Verified reader comparisons must never scan the entire program.
            # In the older full-vs-paged pair only "recent" reads it all.
            if online and policy in PAGED and first["read_bytes"] >= sum(
                    CLIENT[k][0] for k in ("SYSTEM", "PROGRAM")):
                raise ValueError("sealed launch did not avoid reading the complete file")
            if any(("program_cache" in row) != (policy == "recent") for row in report["runs"]):
                raise ValueError("unexpected program cache measurement")
            if policy == "recent":
                retained_pair(report["runs"], online)
        if policies == SLICES:
            retained = retained_pair(report["runs"], online)
            if online:
                values.update(retained)
        if prompt:
            if "close_to_action_ns" in first:
                raise ValueError("close recorded before the first launch")
            if online:
                elapsed = report["runs"][1].get("close_to_action_ns")
                if type(elapsed) is not int or not 0 < elapsed < 1 << 63:
                    raise ValueError("missing or invalid interval between close and reopen")
                values["close_to_action_ns"] = elapsed
        # Old series have only host frame bounds. Never fill gaps with zeros.
        if has_guest_times is None:
            has_guest_times = "guest_window_ms" in first
        if any(("guest_window_ms" in r) != has_guest_times for r in report["runs"]):
            raise ValueError("incomplete guest window times")
        if has_guest_times:
            times = [guest_times(run) for run in report["runs"]]
            if online:
                values.update(times[0])
                values.update({"reopen_" + k: v for k, v in times[1].items()})
        if policies in VERIFIED_PAIRS and any(
                ("guest_start" in row) != stages or ("guest_work" in row) != activity
                for row in report["runs"]):
            raise ValueError("unexpected or missing verified reader stage timing")
        if stages or policies in (BURST, QUAD_WORK):
            for index, row in enumerate(report["runs"]):
                start = tcp.profile.check(row.get("guest_start"), row["pid"], 1, CLIENT["SYSTEM"][0])
                work = work_counters(row, start) if activity else None
                if online:
                    if work is not None:
                        prefix = "reopen_work_" if index else "work_"
                        values.update({prefix + k: v for k, v in work.items()})
                    prefix = "reopen_client_" if index else "client_"
                    values.update({prefix + k: start[k] for k in (*tcp.profile.DURATIONS, "turns")})
        if ("scsi" in first) != (scsi and online) or any("scsi" in row for row in report["runs"][1:]):
            raise ValueError("unexpected or missing cold command profile")
        if scsi and online:
            values.update(reads.checked(first["scsi"], first["read_bytes"],
                                        allow_quad=policy != "pair" and policies != VOLUME,
                                        allow_wide=policy == "wide",
                                        archive=archive_plan(policies, policy)))
            if policies in (QUAD_CPU, CACHE, BALANCE, PROGRESS, *TRACED_PROMPT, ARCHIVE, MEMORY, BURST, QUAD_WORK) and not values["scsi_program_256k"]:
                raise ValueError("missing 256 KiB control or candidate reads")
            if policies == WIDE:
                if policy == "cache" and not values["scsi_program_256k"]:
                    raise ValueError("missing 256 KiB control reads")
                if policy == "wide" and not values["scsi_program_512k"]:
                    raise ValueError("missing 512 KiB candidate reads")
            if policies in (CACHE, WIDE, BALANCE, PROGRESS, *TRACED_PROMPT, ARCHIVE, MEMORY, BURST, QUAD_WORK):
                # A reduction in device bytes is meaningful only after a
                # complete check of the file, on the same physical extent.
                extra = values["scsi_program_bytes"] - CLIENT["PROGRAM"][0]
                if extra < 0:
                    raise ValueError("incomplete cold program read")
                values["program_bytes_above_file_size"] = extra
        if policies in METERED:
            cold = page_counters(first, cold=True)
            # Old runs predate these counters. Do not combine measurements
            # of different versions in the same series.
            if has_retention is None:
                has_retention = "retention" in first
            if ((policies == DISPATCH and not has_retention)
                    or any(("retention" in r) != has_retention for r in report["runs"])):
                raise ValueError("missing retention measurement")
            if has_retention:
                cold.update(retained_counters(first, policy, 0))
            if online:
                warm = page_counters(report["runs"][1], cold=policy != "retain")
                if has_retention:
                    warm.update(retained_counters(report["runs"][1], policy, cold["held_resident"]))
                values.update(cold)
                values.update({"reopen_" + k: v for k, v in warm.items()})
        elif any("page_meter" in run or "retention" in run for run in report["runs"]):
            raise ValueError("unexpected page measurement")
        if fat is not None and fat != actual:
            raise ValueError("different USB allocation")
        fat = actual
        if online:
            if policies in (RETENTION, REUSE, PAGES, VERIFIED, *SMP, *METERED):
                # checked() has verified the next owner, fresh timing and absent network grant.
                second = report["runs"][1]
                values.update({"reopen_" + key: second["host_observed_ns"][key] for key in FRAMES})
                values.update(reopen_read_bytes=second["read_bytes"],
                              reopen_read_operations=second["read_operations"])
            samples[sample] = values
    keys = next(iter(samples.values())).keys()
    by_policy = {p: {k: median(samples[r+"-"+p][k] for r in RANKS) for k in keys} for p in policies}
    control, variant = policies
    changes = [{k: samples[r+"-"+variant][k] - samples[r+"-"+control][k] for k in keys}
               for r in RANKS]
    return dict(efi_sha256=hashes, control=control, variant=variant, common_fat=fat,
                order=[s for s, _, _ in schedule(policies)],
                samples=samples, policy_median=by_policy, paired_change=changes,
                paired_median={k: median(c[k] for c in changes) for k in keys})


def main():
    parser = tcp.arguments(__doc__)
    variant = parser.add_mutually_exclusive_group(required=True)
    variant.add_argument("--quad-work-efi", type=Path,
                         help="overlap SHA-256 of the previous block with the current 256 KiB command")
    variant.add_argument("--burst-efi", type=Path,
                         help="compare 1 and 4 MiB admission turns at the same time limit")
    variant.add_argument("--memory-efi", type=Path,
                         help="map sequential 256 KiB from verified memory in the candidate")
    variant.add_argument("--archive-efi", type=Path,
                         help="Compare system volume reads on the same 256 KiB program profile")
    variant.add_argument("--volume-efi", type=Path,
                         help="Compare 64 and 256 KiB volume reads with the verified program unchanged")
    variant.add_argument("--shared-efi", type=Path,
                         help="Compare retained verified reads with and without a shared 64 KiB block")
    variant.add_argument("--sealed-efi", type=Path,
                         help="compare fresh verified reads to the full scan with prompt offline reopen")
    variant.add_argument("--slices-efi", type=Path,
                         help="Compare 2 MiB and 256 KiB retention units, both with archive retention")
    variant.add_argument("--recent-efi", type=Path,
                         help="Compare a prompt reopen with both program and archive retention")
    variant.add_argument("--reopen-efi", type=Path,
                         help="Compare one offline reopen from touched verified file blocks")
    variant.add_argument("--progress-efi", type=Path,
                         help="Compare verification label cadence on the same two-CPU release profile")
    variant.add_argument("--worker-balance-efi", type=Path,
                         help="Compare worker handoffs on the same two-CPU release profile")
    variant.add_argument("--wide-efi", type=Path,
                         help="Compare 256 and 512 KiB scans with identical in-memory reuse")
    variant.add_argument("--cache-efi", type=Path,
                         help="Reuse scanned bytes until the first frame, without a page table")
    variant.add_argument("--quad-cpu-efi", type=Path,
                         help="Compare CPU admission on two 256 KiB full-file scans")
    variant.add_argument("--quad-efi", type=Path, help="Compare 128 and 256 KiB scans on two CPUs")
    variant.add_argument("--cpu-efi", type=Path, help="Compare CPU admission on two vCPUs with the full file check")
    variant.add_argument("--pair-efi", type=Path, help="Compare paired reads with the ordinary --efi")
    variant.add_argument("--work-efi", type=Path, help="Compare USB work with paired reads in --efi")
    variant.add_argument("--reuse-efi", type=Path, help="Compare bounded same-launch reads with --efi")
    variant.add_argument("--dispatch-efi", type=Path, help="Compare SHA-256 CPU selection on identical page checks")
    variant.add_argument("--retain-efi", type=Path, help="Measure on-read checks with bounded retention")
    variant.add_argument("--verified-efi", type=Path, help="Compare sealed reads and CPU admission with --efi")
    variant.add_argument("--pages-efi", type=Path, help="Compare a sealed release with full-file verification")
    variant.add_argument("--hold-efi", type=Path, help="Compare short system archive retention with --efi")
    parser.add_argument("--measure-stages", action="store_true",
                        help="Require launch timings for both verified readers, including reopen")
    parser.add_argument("--measure-work", action="store_true",
                        help="Require per-process activity in both burst or verified stage kernels")
    parser.add_argument("--program", required=True, type=Path)
    parser.add_argument("--system", required=True, type=Path)
    args = parser.parse_args()
    if args.cpu_accelerator != "kvm" or args.program.name != "Telegram":
        parser.error("requires KVM and the original Telegram")
    if args.measure_stages and args.shared_efi is None and args.volume_efi is None:
        parser.error("--measure-stages requires --shared-efi or --volume-efi")
    if args.measure_work and args.burst_efi is None and not args.measure_stages:
        parser.error("--measure-work requires --burst-efi or --measure-stages")
    if args.burst_efi is not None:
        policies, paths = BURST, dict(cache=args.efi, burst=args.burst_efi)
    elif args.quad_work_efi is not None:
        policies, paths = QUAD_WORK, dict(cache=args.efi, quadwork=args.quad_work_efi)
    elif args.memory_efi is not None:
        policies, paths = MEMORY, dict(cache=args.efi, memory=args.memory_efi)
    elif args.archive_efi is not None:
        policies, paths = ARCHIVE, dict(cache=args.efi, archive=args.archive_efi)
    elif args.volume_efi is not None:
        policies, paths = VOLUME, dict(sealed=args.efi, volume=args.volume_efi)
    elif args.shared_efi is not None:
        policies, paths = SHARED, dict(sealed=args.efi, shared=args.shared_efi)
    elif args.sealed_efi is not None:
        policies, paths = SEALED, dict(recent=args.efi, sealed=args.sealed_efi)
    elif args.slices_efi is not None:
        policies, paths = SLICES, dict(recent=args.efi, slices=args.slices_efi)
    elif args.recent_efi is not None:
        policies, paths = RECENT, dict(cache=args.efi, recent=args.recent_efi)
    elif args.reopen_efi is not None:
        policies, paths = REOPEN, dict(cache=args.efi, reopen=args.reopen_efi)
    elif args.progress_efi is not None:
        policies, paths = PROGRESS, dict(cache=args.efi, progress=args.progress_efi)
    elif args.worker_balance_efi is not None:
        policies, paths = BALANCE, dict(cache=args.efi, balance=args.worker_balance_efi)
    elif args.wide_efi is not None:
        policies, paths = WIDE, dict(cache=args.efi, wide=args.wide_efi)
    elif args.cache_efi is not None:
        policies, paths = CACHE, dict(quad=args.efi, cache=args.cache_efi)
    elif args.quad_cpu_efi is not None:
        policies, paths = QUAD_CPU, dict(quad=args.efi, quadcpu=args.quad_cpu_efi)
    elif args.quad_efi is not None:
        policies, paths = QUAD_SMP, dict(pair=args.efi, quad=args.quad_efi)
    elif args.cpu_efi is not None:
        policies, paths = CPU_SMP, dict(pair=args.efi, cpu=args.cpu_efi)
    elif args.dispatch_efi is not None:
        policies, paths = DISPATCH, dict(pages=args.efi, dispatch=args.dispatch_efi)
    elif args.retain_efi is not None:
        policies, paths = RETAIN, dict(pages=args.efi, retain=args.retain_efi)
    elif args.verified_efi is not None:
        policies, paths = VERIFIED, dict(pair=args.efi, verified=args.verified_efi)
    elif args.pages_efi is not None:
        policies, paths = PAGES, dict(pair=args.efi, pages=args.pages_efi)
    elif args.reuse_efi is not None:
        policies, paths = REUSE, dict(pair=args.efi, reuse=args.reuse_efi)
    elif args.hold_efi is not None:
        policies, paths = RETENTION, dict(pair=args.efi, hold=args.hold_efi)
    elif args.work_efi is not None:
        policies, paths = OVERLAP, dict(pair=args.efi, work=args.work_efi)
    else:
        policies, paths = POLICIES, dict(release=args.efi, pair=args.pair_efi)
    cpus = processor_count(policies)
    digests = images(paths, policies)
    CLIENT["validate"](args.program, CLIENT["PROGRAM"])
    CLIENT["validate"](args.system, CLIENT["SYSTEM"])
    args.out.mkdir(parents=True)
    scsi = policies in SCSI
    for sample, policy, online in schedule(policies):
        boot(args, paths[policy], digests[policy], sample, online, paged=policy in PAGED, cpus=cpus,
             scsi=scsi and online, archive=archive_plan(policies, policy) if online else None,
             prompt=online and policies in PROMPT)
    stats = summary(args.out, digests, policies, scsi=scsi, activity=args.measure_work,
                    prompt=policies in PROMPT, stages=args.measure_stages)
    dest = args.out / "summary"
    dest.mkdir()
    (dest / "results.json").write_text(json.dumps(stats, indent=2) + "\n")
    print("DESKTOP_TCP_PAIRS_PASS", json.dumps(stats["paired_median"]), flush=True)


if __name__ == "__main__":
    main()
