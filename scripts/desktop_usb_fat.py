"""Compare first use on six fresh write-protected volumes with one EFI binary."""
from hashlib import sha256
import json
from pathlib import Path
from statistics import median

import desktop_usb
import frame_timing


RANKS = ("first", "second", "third")
POLICIES = ("standard", "compact")
SAMPLES = tuple(f"{rank}-{policy}" for rank in RANKS
                for policy in (POLICIES[::-1] if rank == "second" else POLICIES))
TIMES = ("press_to_window_log", "run_hold", "press_to_first_frame", "release_to_first_frame",
         "escape_to_exit_log", "escape_to_closed")
COUNTS = ("device_reads_through_first_frame_bytes", "device_read_operations_through_first_frame",
          "device_reads_after_selection_bytes", "device_read_operations_after_selection")
FRAMES = ("home", "programs", "selected", "first", "stable", "moving", "closed")


def sectors(sample, pins):
    if sample not in SAMPLES:
        raise ValueError("unknown FAT comparison sample")
    if sample.endswith("-compact"):
        return desktop_usb.compact_sectors({name: size for name, (size, _) in pins.items()})
    return desktop_usb.SECTORS


def layout(image, sample, pins):
    return read_layout(image, sectors(sample, pins))


def read_layout(image, expected):
    with image.open("rb") as stream:
        stream.seek(desktop_usb.START * 512)
        result = desktop_usb.verify_fat32(stream, stream.read(512), expected)
    if image.stat().st_size != 512 * result["capacity"]:
        raise ValueError("unexpected capacity of protected USB image")
    return result


def measurements(report, sample, pins):
    if "guest_start" in report or "private_reader" in report:
        raise ValueError("unexpected measurement in an ordinary FAT sample")
    return observations(report, sample, pins, sectors(sample, pins))


def frame_bounds(report):
    events = frame_timing.checked(report, ("press_to_first_frame", "release_to_first_frame",
                                           "escape_to_closed"))
    if events is not None:
        times = report["host_observed_ns"]
        first = events["press_to_first_frame"]
        frame_timing.after(first, times["press_to_window_log"])
        frame_timing.after(events["escape_to_closed"], times["escape_to_exit_log"])
        frame_timing.same_capture(first, events["release_to_first_frame"], times["run_hold"])
    return events


def observations(report, sample, pins, size):
    """Common device, host clock and identity checks at the requested capacity."""
    shape = report["fat32"]
    spc = desktop_usb.cluster_sectors(size)
    clusters = shape["clusters"]
    stride, remainder = divmod(size - 32 - clusters * spc, 2)
    required = 2 * ((clusters + 2 + 127) // 128) * 512
    if (set(shape) != {"sectors", "capacity", "sectors_per_cluster", "clusters", "mirror_bytes"}
            or any(type(v) is not int for v in shape.values()) or shape["sectors"] != size
            or shape["capacity"] != desktop_usb.START + size + 2048
            or shape["sectors_per_cluster"] != spc or not 65525 <= clusters <= size // spc
            or remainder or stride % spc or required > 2 * stride * 512
            or shape["mirror_bytes"] != required):
        raise ValueError("inconsistent mirrored FAT32 geometry")
    program = report["program"]
    if (report["sample"] != sample or program not in pins or not program.startswith("/programs/")
            or (report["program_bytes"], report["sha256"]) != pins[program]
            or report["efi_sha256"] != pins["/EFI/BOOT/BOOTX64.EFI"][1]
            or type(report["pid"]) is not int or not 0 < report["pid"] < 1 << 32
            or report["launched_from"] != "files" or report["system_archive"] is not False
            or report["network"] is not False
            or any(type(report[k]) is not int or report[k] != value for k, value in
                   (("device_writes", 0), ("exit", 0), ("escape_strokes", 1), ("run_clicks", 1)))
            or type(report["changed_fraction"]) is not float or not .12 < report["changed_fraction"] <= 1):
        raise ValueError("unexpected client, loader or desktop outcome")
    times = report["host_observed_ns"]
    if (set(times) != set(TIMES) or any(type(v) is not int or v <= 0 for v in times.values())
            or not times["run_hold"] < times["press_to_window_log"] < times["press_to_first_frame"]
            or times["release_to_first_frame"] + times["run_hold"] != times["press_to_first_frame"]
            or times["escape_to_exit_log"] >= times["escape_to_closed"]):
        raise ValueError("inconsistent desktop observations")
    frame_bounds(report)
    io = {k: report[k] for k in COUNTS}
    first, issued, final, total = (io[k] for k in COUNTS)
    body = (pins[program][0] + 511) // 512 * 512
    if (any(type(v) is not int or v <= 0 for v in io.values())
            or first % 512 or final % 512 or first < required + body + 512
            or not first <= final or not issued <= total
            or not issued * 512 <= first <= issued * 65536
            or not total * 512 <= final <= total * 65536
            or not (total - issued) * 512 <= final - first <= (total - issued) * 65536):
        raise ValueError("missing FAT32 reads or inconsistent USB counters")
    return {**{k + "_ns": times[k] for k in TIMES}, **io}


def summarize(root, loader, program, name, pin):
    if program.name != name or (program.stat().st_size, sha256(program.read_bytes()).hexdigest()) != pin:
        raise ValueError("the pinned original input changed")
    digest = sha256(loader.read_bytes()).hexdigest()
    pins = {"/EFI/BOOT/BOOTX64.EFI": (loader.stat().st_size, digest), "/programs/" + name: pin}
    rows = {}
    sizes, frames = {}, {}
    for sample in SAMPLES:
        item = json.loads((root / sample / "results.json").read_text())
        rows[sample] = measurements(item, sample, pins)
        frames[sample] = frame_bounds(item)
        policy = sample.split("-")[1]
        if sizes.setdefault(policy, item["fat32"]) != item["fat32"]:
            raise ValueError("layout changed between fresh boots")
    if sizes["compact"]["mirror_bytes"] >= sizes["standard"]["mirror_bytes"]:
        raise ValueError("no distinct smaller FAT32 layout was exercised")
    fields = tuple(rows[SAMPLES[0]])
    medians = {p: {k: median(rows[f"{r}-{p}"][k] for r in RANKS) for k in fields}
               for p in POLICIES}
    change = [{k: rows[f"{r}-compact"][k] - rows[f"{r}-standard"][k] for k in fields} for r in RANKS]
    return dict(order=SAMPLES, efi_sha256=digest, program_sha256=pin[1], fat32=sizes,
                measurements=rows, medians=medians, compact_minus_standard=change,
                paired_median={k: median(row[k] for row in change) for k in fields},
                **frame_timing.comparison(frames))


def check_frames(folder, *, complete=True):
    # Allow ample overhead for zip headers without resizing the original captures.
    requested = {folder / f"small-{frame}.png" for frame in FRAMES}
    available = set(folder.glob("small-*.png"))
    if not available <= requested or (complete and available != requested):
        raise ValueError("missing or extra desktop captures")
    total = 0
    for image in available:
        if image.is_symlink() or not image.is_file():
            raise ValueError("not an ordinary desktop capture")
        with image.open("rb") as stream:
            if stream.read(24) != bytes.fromhex("89504e470d0a1a0a0000000d494844520000078000000438"):
                raise ValueError("expected original 1920 x 1080 PNG")
        total += image.stat().st_size
    if total > 24_000_000:
        raise ValueError("desktop images exceed the per-boot proof budget")
