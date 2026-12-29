"""Tie full-reader experiments to one cold Telegram boot and teardown."""
import re


def paired_buffers(log, require, guest, medium, body, enabled):
    """Verify the handoff separately from the complete mount proof on both arms."""
    io, cost, proof = guest["ahci"], guest["body_us"], guest["verification"]
    first, size, pairs = medium["first_bytes"], medium["file_bytes"], io["paired"]
    if (medium.get("header_before_open") is not True
            or set(io) - {"bytes", "commands", "paired", "quads"}
            or "linux: Telegram DMA verification" in log or "linux: Telegram initial stack" in log):
        raise ValueError("unexpected header, serial verification or stack policy")
    require("linux: Telegram first sectors ", f"bytes={first}")
    require("linux: Telegram AHCI body ",
            f"commands={io['commands']} paired={pairs} quads=0 bytes={io['bytes']}")
    marker = "linux: Telegram paired buffers"
    if log.count(marker) != int(enabled):
        raise ValueError("missing or unexpected paired buffer marker")
    keys = ("transferred", "offered", "prefix_bytes", "avoided_bytes", "matched", "busy_entry", "busy")
    counts = (0,) * len(keys)
    if enabled:
        fields = "".join(rf" {k}=(0|[1-9][0-9]{{0,9}})" for k in keys)
        counts = tuple(map(int, require(marker, fields).groups()))
        transferred, offered, prefix, avoided, matched, busy_entry, busy = counts
        # Only the fragment in the last table sector can precede a DMA pair.
        # Inline reclamation may supersede an offer. Do not count offers as SHA successes.
        fragment = first - (size - body)
        if (not 0 < matched <= offered <= transferred <= pairs
                or transferred + busy != pairs or not busy <= busy_entry < pairs
                or busy_entry - busy > offered or matched > proof["blocks"] - proof["main_during_read"]
                or prefix > offered * fragment or (fragment and prefix % fragment)
                or avoided != offered * (256 << 10) - prefix or not avoided):
            raise ValueError("invalid paired buffer exchange or no verified handoff")
    fields = ("requests", "work_calls", "receive_calls", "elapsed", "stream", "work", "receive", "transport")
    require("linux: Telegram body us ", " ".join(f"{key}={cost[key]}" for key in fields))
    require("linux: Telegram desktop table pinned ",
            f"bytes={size} elapsed_ms={guest['phases_ms']['to_volume']}")
    require("linux: Telegram read verification ",
            f"prefix={proof['during_read']} blocks={proof['blocks']} main={proof['main_during_read']}")
    require("linux: Telegram verification ",
            " ".join(f"{key}={proof[key]}" for key in ("blocks", "main", "offloaded", "workers")))
    require("linux: Telegram verified 100%")
    require("linux: ORBIMG programs=", "4 libraries=384 source_files=0")
    return {f"guest_buffer_{k}": v for k, v in zip(keys, counts)}


POLICIES = {"thread-stacks": "linux: Telegram thread stacks", "page-gdtr": "linux: Telegram page gdtr"}


def full_boot(log, guest, cpus, enabled, mapped_ms, *, paired=None, policy=None):
    """Only accept the ordinary offline reader and a single ordered launch."""
    if any(marker in log for marker in ("PANIC:", "Exception Type", "linux: Telegram idle ",
                                        "linux: Telegram prepared in dock", "linux: Telegram left standby",
                                        "linux: Telegram demand ",
                                        "linux: Telegram primary ", "linux: Telegram sparse tlb ")):
        raise ValueError("unexpected reader, fault or other policy in full-reader comparison")
    if policy is not None and (policy not in POLICIES or paired is not None):
        raise ValueError("invalid initial stack policy")
    for key, marker in POLICIES.items():
        if log.count(marker) != int(enabled and key == policy):
            raise ValueError(f"missing, duplicate or unexpected {key} marker")
    position = 0

    def require(prefix, suffix=""):
        nonlocal position
        line = re.search(rf"^{re.escape(prefix)}{suffix}$", log, re.M)
        if not line or line.start() < position or log.count(prefix) != 1:
            raise ValueError(f"missing, duplicate or out-of-order full-reader marker: {prefix}")
        position = line.end()
        return line

    require("Orbita OS: UEFI entry reached")
    require("Orbita OS: smp AP bring-up ", f"started_cpus={cpus} firmware_aps={cpus-1}")
    if (type(guest.get("files")) is not int or guest["files"] < 1
            or any(type(row.get("clients")) is not int or row["clients"] < 1
                   or type(row.get("calls")) is not int or row["calls"] < 1
                   or type(row.get("releases")) is not int or row["releases"] < 0
                   for row in (guest, guest["stop"]))):
        raise ValueError("invalid full profile or client count")
    if paired is not None:
        metrics = paired_buffers(log, require, guest, *paired, enabled)
    elif "linux: Telegram paired buffers" in log:
        raise ValueError("unexpected buffer policy in a stack comparison")
    require("linux: verified profile=telegram ", f"files={guest['files']} mount_ms={guest['mount_ms']}")
    require("linux: Telegram waiting for first window")
    if paired is None:
        marker = require("linux: Telegram initial stack ",
                         r"committed=([1-9][0-9]*) pending=(0|[1-9][0-9]*) guards=2")
        pages = tuple(map(int, marker.groups()))
        if pages != ((16, 2032) if enabled or policy else (2048, 0)):
            raise ValueError("wrong initial stack mapping for this arm")
        metrics = dict(guest_initial_stack_pages=pages[0], guest_pending_stack_pages=pages[1],
                       guest_initial_stack_bytes=pages[0] * 4096)
    require("linux: Telegram mapped private root ", f"sdk=0 network=offline elapsed_ms={mapped_ms}")
    for phase in ("first", "stop"):
        info = guest if phase == "first" else guest["stop"]
        elapsed = info["first_frame_ms" if phase == "first" else "elapsed_ms"]
        require(f"linux: Telegram {phase} elapsed_ms=",
                rf"{elapsed} calls={info['calls']} timers={info['timers']} enosys=0 "
                rf"clients={info['clients']} protocol_errors=0 frames={info['frames']} "
                rf"releases={info['releases']} notices=[0-9]+ last=none")
        if phase == "first" and policy == "thread-stacks":
            pending = 0
            if enabled:
                match = require(POLICIES[policy], r" first pending=([1-9][0-9]{0,9})")
                pending = int(match[1])
                # The sparse address window spans 32 PML4 entries, 4 KiB pages.
                if pending >= (32 << 39) // 4096:
                    raise ValueError("worker stacks exceed the process address window")
            metrics["guest_worker_pending_pages"] = pending
        if phase == "first" and policy == "page-gdtr" and enabled:
            require(POLICIES[policy], " first owner=1")
    require("desktop job telegram exit=", r"0 slices=[1-9][0-9]*(?: .*)?")
    return metrics
