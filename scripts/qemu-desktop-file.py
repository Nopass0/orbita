#!/usr/bin/env python3
"""Cold, offline desktop launch of the unchanged x86-64 Telegram executable.

Use the official Telegram 7.5.4 Linux executable and a separate system volume
from build-source-desktop.py. The temporary program disk has no Telegram bundle,
updater, prepared process, launcher shortcut, or desktop settings.
"""
from pathlib import Path
import hashlib
import json
import re
import subprocess
import time

import desktop_usb
import elf_telegram as tg
from source_desktop_profile import (ARCHIVE_IO, RESPONSE, archive_transfers, fork_activity,
                                    response_activity, response_ready, scheduler_activity)
from gui_fixture import actions, arguments, gui, run

PROGRAM = (279234536, "739bd108eee6ade6274f9baa72047ed0c82db78a5313c29f3313adca3b2718e2")
LOCK = Path(__file__).resolve().parents[1] / "crates/orbita-linux-abi/profiles/source-desktop.lock"
SIZE, DIGEST = LOCK.read_text("ascii").split()
SYSTEM = (int(SIZE), DIGEST)
INDEX_SIZE, INDEX_HASH = LOCK.with_name("source-desktop-index.lock").read_text("ascii").split()
INDEX = (int(INDEX_SIZE), INDEX_HASH)
DIRECTORY = "/system/desktop.idx"
MAIN = "/programs/Telegram"
LIBRARIES = "/system/desktop.tar"
STOP = ("PANIC:", "Exception Type", "desktop job wayland exit=", "desktop: load telegram",
        "linux: Telegram mapped", "source-window: rejected", "desktop-volume: unavailable",
        "desktop-disk: refused ", "desktop-disk: failed ", "desktop-disk: stage=refused ")


def contents(stream):
    digest = hashlib.sha256()
    size = 0
    while part := stream.read(1024 * 1024):
        digest.update(part)
        size += len(part)
    return size, digest.hexdigest()


def validate(path, pin):
    if not path.is_file() or path.is_symlink() or path.stat().st_size != pin[0]:
        raise ValueError(f"wrong input type or length for {path.name}")
    with path.open("rb") as source:
        if contents(source) != pin:
            raise ValueError(f"unexpected {path.name} digest")


def check_media(image, indexed=False):
    files = [(MAIN, PROGRAM), (LIBRARIES, SYSTEM)]
    if indexed:
        files.append((DIRECTORY, INDEX))
    for name, pin in files:
        with subprocess.Popen(["mcopy", "-i", image, "::" + name, "-"], stdout=subprocess.PIPE) as copy:
            result = contents(copy.stdout)
            if copy.wait(timeout=20) or result != pin:
                raise ValueError(f"unexpected bytes on the program medium at {name}")


def medium(image, program, system, *, usb_loader=None, index=None):
    """Copy bytes verbatim to a disposable data disk. No guest application is run here."""
    validate(program, PROGRAM)
    validate(system, SYSTEM)
    files = [(program, MAIN), (system, LIBRARIES)]
    if index is not None:
        validate(index, INDEX)
        files.append((index, DIRECTORY))
    if image.exists() or image.is_symlink():
        raise ValueError("need a fresh medium")
    if usb_loader is not None:
        desktop_usb.create(image, usb_loader, files)
        check_media(desktop_usb.partition(image), index is not None)
        print("verified protected USB loader, raw desktop and libraries", flush=True)
        return
    subprocess.run(["mkfs.fat", "-C", "-F", "16", "-s", "16", "-n", "ORBITA",
                    image, str(336 * 1024)], check=True, timeout=30)
    subprocess.run(["mmd", "-i", image, "::/pkg", "::/programs", "::/system"], check=True, timeout=30)
    for source, target in files:
        subprocess.run(["mcopy", "-i", image, source.resolve(), "::" + target], check=True, timeout=80)
    check_media(image, index is not None)
    print("verified raw desktop and libraries", PROGRAM[0], SYSTEM[0], flush=True)


def session_start(before):
    if (before.count("UEFI entry reached") != 1
            or before.count("desktop-volume: programs=1 deferred=true") != 1
            or "desktop-disk: stage=" in before or "desktop-archive:" in before
            or "desktop-volume: verified_" in before or ARCHIVE_IO in before
            or any(tag in before for tag in (*STOP, "desktop-reader:", "desktop-source:",
                                             "packages: read on demand ", "packages: acquisition ", "native: ", "shell-clock:",
                                             "desktop: load wayland ", "linux: Wayland content "))):
        raise ValueError("a program already ran or the medium was not mounted cold")


def disk_counters(one, began, checked, frame):
    """The shape of the executable and read gate are fixed for this test."""
    keys = ("time_us", "metadata_commands", "metadata_sectors", "commands", "sectors",
            "reads", "bytes", "extents", "errors", "wait_ns", "clock_ok")
    samples = {}
    for stage, expected in (("begin", began), ("checked", checked), ("first", frame)):
        marker = f"desktop-disk: stage={stage} "
        values = one(marker, marker + " ".join(k + r"=(\d+)" for k in keys))
        row = dict(zip(keys, values, strict=True))
        if row.pop("time_us") != expected or row["errors"] or row.pop("clock_ok") != 1:
            raise ValueError("disk record from a different or failed launch")
        samples[stage] = row
    early, gate, visible = (samples[key] for key in ("begin", "checked", "first"))
    if (any(early.values()) or gate["reads"] != 9 or gate["bytes"] != 4789
            or not gate["extents"] or not gate["metadata_commands"] or gate["commands"] < 9
            or gate["metadata_sectors"] < gate["metadata_commands"]
            or any(visible[key] != gate[key] for key in ("extents", "metadata_sectors", "metadata_commands"))
            or any(visible[key] < gate[key] for key in gate)
            or any(visible[key] == gate[key] for key in ("commands", "sectors", "reads"))
            or not gate["bytes"] < visible["bytes"] < PROGRAM[0]
            or visible["sectors"] * 512 >= PROGRAM[0]
            or not visible["wait_ns"] <= (frame-began+visible["commands"]+visible["metadata_commands"]) * 1000):
        raise ValueError("inconsistent program I/O or read the entire executable")
    for row in (gate, visible):
        if (row["sectors"] < row["commands"] or row["sectors"] * 512 < row["bytes"]
                or row["sectors"] > row["commands"] * 128):
            raise ValueError("bad physical sector accounting")
    return samples


def archive_counters(log, one, began, checked, frame):
    """Bind library reads to the same executable and to the same first frame."""
    rows = {}
    if (log.count("desktop-archive:") != 3 or log.count("desktop-volume: verified_") != 1
            or f"packages: read on demand bytes={SYSTEM[0]} " in log
            or f"packages: pipeline bytes={SYSTEM[0]} " in log):
        raise ValueError("unexpected whole archive or missing archive counters")
    value, = one("desktop-volume: verified_index=", r"desktop-volume: verified_index=(\d+)")
    if value != INDEX[0] or not (log.find("desktop-source: reader=")
            < log.find("desktop-volume: verified_index=") < log.find("desktop: load wayland ")):
        raise ValueError("missing index verification for the admitted volume")
    for stage, expected in (("begin", began), ("checked", checked), ("first", frame)):
        tag = f"desktop-archive: stage={stage} "
        when, sectors, wait = one(tag, tag + r"time_us=(\d+) sectors=(\d+) wait_ns=(\d+)")
        if when != expected or log.find(tag) < log.find(f"desktop-disk: stage={stage} "):
            raise ValueError("inconsistent archive stage")
        following = {"begin": "native: Linux ", "checked": f"packages: acquisition bytes={INDEX[0]} ",
                     "first": "linux: Wayland view presented "}[stage]
        if log.find(tag) >= log.find(following):
            raise ValueError("out-of-order archive accounting")
        if stage != "first":
            if (sectors, wait) != (0, 0):
                raise ValueError("early library read")
        elif (not 0 < sectors * 512 < SYSTEM[0] or not 0 < wait <= (frame-checked+sectors) * 1000):
            raise ValueError("invalid measured library demand")
        rows[stage] = dict(sectors=sectors, wait_ns=wait)
    return dict(index_bytes=INDEX[0], index_sha256=INDEX[1], archive=rows)

def media_stats(qmp, *, operations=False):
    """QEMU independent device accounting, including all FAT metadata."""
    rows = [r["stats"] for r in qmp.call("query-blockstats") if r.get("device") == "pkg"]
    if len(rows) != 1 or rows[0]["wr_bytes"] != 0 or rows[0]["wr_operations"] != 0:
        raise ValueError("program disk was not kept read-only")
    if operations:
        values = rows[0].get("rd_bytes"), rows[0].get("rd_operations")
        if any(type(n) is not int or n < 0 for n in values):
            raise ValueError("missing read-only device statistics")
        return values
    return rows[0]["rd_bytes"]


def summarize(log, changed, *, disk=False, usb=False, indexed=False, response=False,
              archive_io=None, scheduler=None):
    """Require a reader, a checked system and one interactive unregistered window."""
    if indexed and not disk:
        raise ValueError("indexed launch requires a protected program medium")
    if not indexed and ("desktop-archive:" in log or "desktop-volume: verified_index" in log):
        raise ValueError("unexpected indexed system")
    if usb:
        if not disk:
            raise ValueError("expected USB disk accounting")
        desktop_usb.require_protected(log)
    elif "usb: protected BOT " in log:
        raise ValueError("unexpected USB source")
    if (not 0.04 < changed <= 1 or log.count("UEFI entry reached") != 1
            or any(tag in log for tag in STOP)):
        raise ValueError("failed offline transition")
    def one(prefix, pattern):
        lines = [line for line in log.splitlines() if line.startswith(prefix)]
        match = re.fullmatch(pattern, lines[0]) if len(lines) == 1 and log.count(prefix) == 1 else None
        if not match:
            raise ValueError(f"expected one record for {prefix}")
        return tuple(map(int, match.groups()))
    began, stopped = one("desktop-reader:", rf"desktop-reader: pid=1 status=0 bytes={PROGRAM[0]} "
                         r"metadata=4041 begin_us=(\d+) stopped_us=(\d+)")
    checked, loaded, ready = one("desktop-source: reader=", "desktop-source: reader=1 prefix=736 regions=3 "
                                 rf"imports=32767 system_bytes={SYSTEM[0]} checked_us=(\d+) "
                                 r"loaded_us=(\d+) ready_us=(\d+)")
    queued, = one("desktop-source: queued", r"desktop-source: queued pid=2 time_us=(\d+)")
    mount, = one("desktop: native window opened wayland ", r"desktop: native window opened wayland pid=2 mount_ms=(\d+)")
    def acquisition(size):
        marker = f"packages: acquisition bytes={size} "
        read, finish, start = one(marker, marker + r"cluster=\d+ read_us=(\d+) finish_us=(\d+) begin_us=(\d+)")
        return start, start + read + finish, read, finish
    metadata_size = INDEX[0] if indexed else SYSTEM[0]
    system, end, _, _ = acquisition(metadata_size)
    one("native: Linux ", r"native: Linux ring3 pid=1 calls=\d+ exit=0 load_ms=\d+ run_ms=\d+ peak_threads=1 unknown=0")
    one("desktop: load wayland ", r"desktop: load wayland pid=2 mapping\+image=\d+ms sdk_pages=0")
    one("linux: Wayland mapped ", r"linux: Wayland mapped private root sdk=0 network=offline name=Telegram elapsed_ms=\d+")
    frame, = one("source-window: frame_us=", r"source-window: frame_us=(\d+)")
    calls, frames = one("linux: Wayland first ",
                        r"linux: Wayland first elapsed_ms=\d+ calls=(\d+) timers=\d+ enosys=0 clients=\d+ "
                        r"protocol_errors=0 frames=(\d+) releases=\d+ notices=\d+ last=none")
    order = [f"packages: acquisition bytes={PROGRAM[0]} ", "native: Linux ", "desktop-reader:",
             f"packages: acquisition bytes={metadata_size} ", "desktop-source: reader=", "desktop: load wayland ",
             "desktop-source: queued", "linux: Wayland mapped ", "linux: Wayland content ",
             "source-window: frame_us=", "linux: Wayland view presented ", "linux: Wayland first ",
             "desktop: native window opened wayland ", "linux: Wayland view updated after pointer input"]
    if disk:
        counts = disk_counters(one, began, checked, frame)
        if (log.count("desktop-disk: stage=") != 3 or log.count("desktop-disk: fixture=") != int(not usb)
                or f"packages: read on demand bytes={PROGRAM[0]} " in log):
            raise ValueError("mixed a whole-file loader with range measurements")
        if not usb:
            fixture = re.findall(r"^desktop-disk: fixture=(tcg|kvm) port=1 sectors=688128$", log, re.M)
            if len(fixture) != 1 or log.find("desktop-disk: fixture=") > log.find("desktop-disk: stage="):
                raise ValueError("missing cold disk fixture")
        start = done = began
        source = dict(disk=counts)
        if indexed:
            source.update(archive_counters(log, one, began, checked, frame))
        if usb:
            source["usb"] = dict(write_protected=True, sectors=desktop_usb.SECTORS)
        order[0] = "desktop-disk: stage=begin "
        order.insert(order.index("desktop-reader:") + 1, "desktop-disk: stage=checked ")
        order.insert(order.index("source-window: frame_us=") + 1, "desktop-disk: stage=first ")
    else:
        if "desktop-disk:" in log:
            raise ValueError("unexpected disk launch")
        start, done, read_us, finish_us = acquisition(PROGRAM[0])
        if read_us == 0:
            raise ValueError("missing source read")
        source = dict(source_read_us=read_us, source_finish_us=finish_us)
    places = [log.find(marker) for marker in order]
    stages = [start, done, began, stopped, checked, system, end, loaded, ready, queued, frame]
    if (not start or not calls or not frames or frame <= queued or stages != sorted(stages)
            or -1 in places or places != sorted(places) or log.count("packages: acquisition ") != (1 if disk else 2)):
        raise ValueError("source window did not reach a verified interactive frame")
    observation = response_activity(log, response)
    if scheduler is not None and (not disk or usb or indexed or not response):
        raise ValueError("scheduler comparison requires the AHCI system volume and click timing")
    observation.update(scheduler_activity(log, scheduler, calls, frame - queued))
    observation.update(archive_transfers(log, archive_io, frame, None if usb else source.get("archive")))
    return dict(**observation, source_bytes=PROGRAM[0], sha256=PROGRAM[1], system_bytes=SYSTEM[0],
                **source, acquisition_to_frame_us=frame-start,
                acquisition_to_queue_us=queued-start, queue_to_frame_us=frame-queued,
                reader_us=stopped-began, admitted_us=checked-stopped,
                system_read_us=loaded-checked, system_check_us=ready-loaded, mount_ms=mount,
                first_calls=calls, first_frames=frames, changed=round(changed, 5), clicks=1, pid=2)


def transfer_stats(log, verified, *, protected=False, usb_pair=False):
    """Ensure reuse is explicit and bound to this cold system read."""
    paired = "packages: usb observed"
    if (usb_pair and not (protected and verified)) or log.count(paired) != int(usb_pair):
        raise ValueError("missing or unexpected USB command counts")
    tag = "desktop-volume: verified_transfer="
    if not verified:
        if tag in log:
            raise ValueError("unexpected system verification result")
        return {}
    stamp = tag + "true"
    lines = log.splitlines()
    prefix = f"packages: pipeline bytes={SYSTEM[0]} "
    reports = [line for line in lines if line.startswith(prefix)]
    if (log.count(tag) != 1 or lines.count(stamp) != 1 or len(reports) != 1
            or not 0 <= log.find(prefix) < log.find(f"packages: acquisition bytes={SYSTEM[0]} ")
            < log.find("desktop-source: reader=") < log.find(stamp) < log.find("desktop: load wayland ")):
        raise ValueError("missing or stale system verification")
    match = re.fullmatch(prefix + r"cluster=(\d+) callback_bytes=(\d+)", reports[0])
    if not match or int(match[2]) > SYSTEM[0]:
        raise ValueError("invalid system transfer")
    token = f"packages: acquisition bytes={SYSTEM[0]} cluster={match[1]} "
    if log.count(token) != 1:
        raise ValueError("mismatched FAT entries for system transfer")
    active = int(match[2])
    result = dict(verified_transfer=True, system_callback_bytes=active)
    if usb_pair:
        # The fixed test image places the pinned archive contiguously.
        # Verify the exact final run as well as the total sector coverage.
        sectors = SYSTEM[0] // 512
        full, tail = divmod(sectors, 256)
        commands, pairs = full + int(tail > 0), full + int(tail > 128)
        counts = f"{paired} commands={commands} pairs={pairs} sectors={sectors}"
        i = lines.index(reports[0])
        if (SYSTEM[0] % 512 or not pairs or i < 1 or lines[i - 1] != counts
                or SYSTEM[0] - active != (tail or 256) * 512):
            raise ValueError("inconsistent USB archive commands or overlap")
        result["system_usb"] = dict(commands=commands, pairs=pairs, sectors=sectors)
    elif protected and (active % 512 or not 0 < SYSTEM[0] - active <= 128 * 512):
        raise ValueError("missing protected transfer overlap or invalid final run")
    return result


def owner_activity(log, mode):
    """One owner sample per first frame. Do not export arbitrary serial text."""
    prefix = "linux: Wayland owner first "
    gdtr = "linux: Wayland page gdtr"
    if mode not in (None, "plain", "profile", "compact", "gdtr"):
        raise ValueError("unknown owner mode")
    if mode != "gdtr" and gdtr in log:
        raise ValueError("unexpected GDTR owner report")
    if mode is None and prefix not in log:
        return {}
    if mode == "plain":
        if prefix in log:
            raise ValueError("unexpected entry profiling")
        return {}
    matches = re.findall(r"^linux: Wayland owner first compact=([01]) entries=(\d+) checks=(\d+) "
                         r"check_ns=(\d+) faults=(\d+) resolve_ns=(\d+)$", log, re.M)
    if len(matches) != 1 or log.count(prefix) != 1:
        raise ValueError("need one owner record")
    compact, entries, checks, check_ns, faults, resolve_ns = map(int, matches[0])
    if (mode is not None and (mode == "compact") != bool(compact)
            or not entries or checks != (3-compact)*entries + 2*faults):
        raise ValueError("inconsistent owner profile")
    owner = dict(compact=compact, entries=entries, checks=checks, check_ns=check_ns,
                 faults=faults, resolve_ns=resolve_ns)
    if mode == "gdtr":
        # Require the ordinary check count, no compact shortcut, and a
        # second hardware observation after the owner counters closed.
        lines = log.splitlines()
        position = next(i for i, line in enumerate(lines) if line.startswith(prefix))
        if (log.count(gdtr) != 1 or position + 1 >= len(lines)
                or lines[position + 1] != gdtr + " first owner=1"
                or not faults or not check_ns or not resolve_ns):
            raise ValueError("missing or inconsistent GDTR owner report")
        owner["gdtr"] = True
    return dict(owner=owner)


def checkpoints(out):
    """Save only boolean observations, including on failed or incomplete runs."""
    serial = out / "serial.log"
    if not serial.is_file():
        return
    text = serial.read_text(errors="replace")
    marks = dict(boot="Orbita OS: UEFI entry reached", cold="desktop-volume: programs=1 deferred=true",
                 fixture="desktop-disk: fixture=", command="desktop-disk: stage=begin ",
                 disk_gate="desktop-disk: stage=checked ", disk_frame="desktop-disk: stage=first ",
                 reader="desktop-reader:", system="desktop-source: reader=", queued="desktop-source: queued ",
                 mapped="linux: Wayland mapped ", frame="source-window: frame_us=",
                 window="desktop: native window opened wayland ", click="view updated after pointer input")
    progress = {key: (tag in text) for key, tag in marks.items()}
    progress["stopped"] = any(tag in text for tag in STOP)
    (out / "checkpoints.json").write_text(json.dumps(progress, indent=2) + "\n")


def exercise(qmp, out, root, verifier, *, disk=None, owner=None, verified=False, fork=None,
             indexed=False, response=False, archive_io=None, scheduler=None, usb_pair=False):
    serial = root / "serial.log"
    key, command, capture, _ = actions(qmp, out, root, verifier, "desktop")
    gui["wait_ready"](serial, "software", 180)
    key("ctrl", "alt", "t")
    capture("terminal")
    before = serial.read_text(errors="replace")
    session_start(before)
    disk_before = media_stats(qmp) if disk else 0
    usb = disk == "usb"
    if usb:
        desktop_usb.require_protected(before)
    elif disk and f"desktop-disk: fixture={disk} port=1 sectors=688128" not in before.splitlines():
        raise RuntimeError("immutable test medium missing or used before the command")
    launch = time.monotonic()
    print("requesting first command", MAIN, flush=True)
    command("bg --window " + MAIN)

    def current():
        text = serial.read_text(errors="replace")
        if not text.startswith(before) or any(tag in text for tag in STOP):
            raise RuntimeError("desktop program stopped, see private serial log")
        return text

    pending = ["desktop-disk: stage=begin " if disk else "packages: read on demand ", "desktop-reader:", "desktop-source: reader=",
               "desktop-source: queued", "linux: Wayland first ", "desktop: native window opened wayland "]
    while time.monotonic() - launch < 1050:
        text = current()
        while pending and pending[0] in text:
            print("observed", pending.pop(0).strip(), flush=True)
        if "desktop: native window opened wayland " in text:
            break
        time.sleep(.3)
    else:
        raise TimeoutError("no first frame")
    deadline = time.monotonic() + 200
    previous = None
    while time.monotonic() < deadline:
        current()
        frame = capture("first" if previous is None else "welcome")
        button = tg.welcome_button(frame)
        if button is not None and button == previous:
            break
        previous = button
    else:
        raise TimeoutError("no stable Telegram welcome button")
    before_click = current()
    if "view updated after pointer input" in before_click or RESPONSE in before_click:
        raise RuntimeError("unexpected input before welcome click")
    tg.welcome_input(qmp, *button[:2], quick=False)
    deadline = time.monotonic() + 200
    while time.monotonic() < deadline:
        current()
        after = capture("after-click")
        changed = tg.transition(frame, after, button)
        observed = current()
        if (changed > .04 and tg.past_header(after, button)
                and "view updated after pointer input" in observed
                and (not response or response_ready(observed))):
            break
    else:
        raise TimeoutError("missing visible transition or requested input measurement")
    final = current()
    result = summarize(final, changed, disk=bool(disk), usb=usb, indexed=indexed,
                       response=response, archive_io=archive_io, scheduler=scheduler)
    result.update(owner_activity(final, owner))
    result.update(transfer_stats(final, verified, protected=usb, usb_pair=usb_pair))
    result.update(fork_activity(final, fork))
    if disk:
        total = media_stats(qmp) - disk_before
        counted = result["disk"]["first"]
        minimum = (counted["sectors"] + counted["metadata_sectors"]) * 512
        minimum += (INDEX[0] + result["archive"]["first"]["sectors"] * 512) if indexed else SYSTEM[0]
        if total < minimum:
            raise ValueError("more reported sectors than the device actually served")
        result["device_before_bytes"] = disk_before
        result["device_through_click_bytes"] = total
    image = root / "packages.img"
    check_media(desktop_usb.partition(image) if usb else image, indexed)
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ORBITA_DIRECT_DESKTOP_PASS", json.dumps(result), flush=True)


def main():
    parser = arguments(__doc__)
    parser.add_argument("--program", required=True, type=Path)
    parser.add_argument("--system", required=True, type=Path)
    media = parser.add_mutually_exclusive_group()
    media.add_argument("--disk", action="store_true", help="require immutable FAT16 range reads")
    media.add_argument("--usb", action="store_true", help="boot the loader and source on one protected FAT32 USB disk")
    parser.add_argument("--usb-pair", action="store_true",
                        help="require measured paired READ(10) of the full protected USB archive")
    parser.add_argument("--owner", choices=("plain", "profile", "compact", "gdtr"),
                        help="verify the selected owner profile at the first frame")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--index", type=Path, help="require page-verified demand reads of the system tar")
    mode.add_argument("--verified-transfer", action="store_true",
                        help="require admission to reuse the authenticated system allocation")
    parser.add_argument("--fork", choices=("copy", "cow"), help="require a profiled cold fork")
    parser.add_argument("--response", action="store_true",
                        help="also require a same-surface sample after stream drain (animation possible)")
    parser.add_argument("--archive-io", choices=("plain", "batch"),
                        help="require measured AHCI commands for the indexed system archive")
    parser.add_argument("--scheduler", choices=("plain", "repeat"),
                        help="compare startup FIFO handoffs on a fresh one-CPU KVM boot")
    args = parser.parse_args()
    if args.usb_pair and (not args.usb or args.index is not None):
        parser.error("--usb-pair requires --usb without --index")
    if args.scheduler and (args.cpu_accelerator != "kvm" or not args.disk or not args.verified_transfer
                           or args.owner != "compact" or not args.response or args.fork):
        parser.error("--scheduler needs KVM, --disk, --verified-transfer, --owner compact, --response and no --fork")
    if args.archive_io and (args.index is None or not args.disk):
        parser.error("--archive-io requires --disk and --index")
    if args.index is not None and not (args.disk or args.usb):
        parser.error("--index requires --disk or --usb")
    args.pkg = lambda image: medium(image, args.program, args.system, index=args.index,
                                    usb_loader=args.efi if args.usb else None)
    def trial(*values):
        exercise(*values, disk="usb" if args.usb else args.cpu_accelerator if args.disk else None,
                 owner=args.owner, verified=args.verified_transfer or (args.usb and args.index is None),
                 indexed=args.index is not None, fork=args.fork, response=args.response,
                 archive_io=args.archive_io, scheduler=args.scheduler, usb_pair=args.usb_pair)
    try:
        run(args, trial, network=False, cpus=1, memory_mib=3072, private_medium=args.disk, usb_boot=args.usb)
    finally:
        checkpoints(args.out)


if __name__ == "__main__":
    main()
