"""Compare six fresh offline installer boots on the same USB payload sectors.

Count individual SCSI READ commands for the verified helper through the first
observed window receipt. Keep the device totals and Setup pixels independent.
"""
from copy import copy
from functools import partial
import json
from pathlib import Path
from statistics import median
import tempfile

import desktop_tool as identity
import desktop_tool_public as tool
import desktop_usb
import desktop_usb_index as placement
import desktop_usb_reads as proof
import gui_fixture

ARMS = ("control", "paired")
ORDER = (*ARMS, *reversed(ARMS), *ARMS)
MAIN = "/programs/" + identity.PARENT
HELPER = MAIN + ".tools/" + identity.NAME
CONFIG = MAIN + ".files/launcher.conf"
COMMON = {MAIN: identity.PARENT_PIN, HELPER: identity.TOOL_PIN, CONFIG: tool.CONFIG}
LOADER = "/EFI/BOOT/BOOTX64.EFI"
WIDE = 256
SECTOR = 512


def ranges(data, window, layout, sectors, reads):
    """Attribute only whole commands inside the actual helper, excluding FAT padding."""
    result = proof.summarize(data, window, layout, [MAIN, HELPER], sectors, reads)
    if not result["matches_device_bytes"] or not result["window_observed"]:
        raise ValueError("unmatched device bytes or missing window")
    file = result["files"][1]
    base = file["lba"]
    limit = base + (identity.TOOL_PIN[0] + SECTOR - 1) // SECTOR
    commands = []
    for row in data[:window].splitlines(keepends=True):
        start, count = map(int, proof.READ.fullmatch(row).groups())
        if start + count <= base or start >= limit:
            continue
        if (start < base or start + count > limit or len(commands) >= 2048
                or count == WIDE and ((start - base) % 8 or (start - base + count) * SECTOR > identity.TOOL_PIN[0])):
            raise ValueError("ambiguous or excessive helper commands")
        commands.append([start - base, count])
    if (not commands or len(commands) != file["commands"]
            or sum(n for _, n in commands) != file["requested"]):
        raise ValueError("helper attribution disagrees with the protected FAT allocation")
    result.update(helper_sector_ranges=commands, sector_bytes=SECTOR)
    return result


class Trace(proof.Trace):
    def result(self, pins, sectors, reads):
        # A and B keep the exact same main, helper and config before the
        # varying EFI. No disk or QMP access is added during the measurement.
        if {k: v for k, v in pins.items() if k != LOADER} != COMMON or sectors != desktop_usb.SECTORS:
            raise ValueError("unexpected installer input")
        layout = placement.allocation_for(self.path.parent / "packages.img",
                                          {name: (name, pins[name][0]) for name in (MAIN, HELPER)})
        return ranges(self.snapshot(), self.window, layout, sectors, reads)


def coverage(commands):
    """Compare actual byte coverage independently of command boundaries."""
    touched = set()
    for start, count in commands:
        if (type(start) is not int or type(count) is not int or not 0 <= start
                or not 1 <= count <= WIDE or (start + count - 1) * SECTOR >= identity.TOOL_PIN[0]):
            raise ValueError("invalid helper range")
        touched.update(range(start, start + count))
    return touched


def sample(report, arm):
    job, trace = report["job"], report["usb_reads"]
    commands = trace["helper_sector_ranges"]
    if (report["app"] != identity.PARENT or report["network"] is not False or report["disk_writes"] != 0
            or report["result"] != "installer_cancel_observed" or report["interaction_confirmed"] is not True
            or report["vendor_sha256"] != tool.release.PROGRAMS[identity.PARENT][0]
            or trace["window_observed"] is not True or trace["matches_device_bytes"] is not True
            or trace["all_requested_bytes"] != report["device_bytes"] or trace["sector_bytes"] != SECTOR
            or not 0 < len(commands) == trace["files"][1]["commands"]
            or sum(n for _, n in commands) != trace["files"][1]["requested"]
            or arm == "control" and any(n > 128 for _, n in commands)):
        raise ValueError("invalid or unmatched offline sample")
    active = coverage(commands)
    wide = [start for start, n in commands if n == WIDE]
    if any(start % 8 or (start + WIDE) * SECTOR > identity.TOOL_PIN[0] for start in wide):
        raise ValueError("wide command crosses a page boundary or file tail")
    return dict(mount_ms=job["mount_ms"], window_log_ns=report["window_log_ns"],
                paused_upper_ns=report["setup"]["paused"]["upper_ns"],
                helper_scsi_commands=len(commands), helper_128k_commands=len(wide),
                helper_requested_bytes=sum(n for _, n in commands) * SECTOR,
                helper_unique_sector_bytes=len(active) * SECTOR,
                total_device_bytes=report["device_bytes"], total_device_operations=report["operations"])


def compare(runs):
    """Match the pre-window sectors in each control to each 128 KiB command."""
    rows, loaders = [], {}
    if len(runs) != len(ORDER):
        raise ValueError("expected three matched pairs")
    for arm, report in zip(ORDER, runs, strict=True):
        media = report["media"]
        current = [(f["lba"], f["sectors"]) for f in report["usb_reads"]["files"]]
        if not rows:
            layout = current
        if (report["arm"] != arm or current != layout or set(media) != {*COMMON, LOADER}
                or any(tuple(media[k]) != v for k, v in COMMON.items())
                or loaders.setdefault(arm, media[LOADER]) != media[LOADER]):
            raise ValueError("changed boot order, executable or physical layout")
        rows.append(sample(report, arm))
    if loaders["control"][1] == loaders["paired"][1]:
        raise ValueError("same EFI in both arms")
    pairs = []
    for i in range(0, len(runs), 2):
        a, b = (i, i+1) if ORDER[i] == "control" else (i+1, i)
        original = runs[a]["usb_reads"]["helper_sector_ranges"]
        changed = runs[b]["usb_reads"]["helper_sector_ranges"]
        prior, current = coverage(original), coverage(changed)
        # Compare the complete sequence, including repeats. Byte coverage
        # alone cannot distinguish two consecutive reads from a later seek.
        split = []
        for at, count in changed:
            if count == WIDE:
                split.extend([[at, 128], [at + 128, 128]])
            else:
                split.append([at, count])
        wide = [at for at, count in changed if count == WIDE]
        matches = [at for at in wide if prior.issuperset(range(at, at + WIDE))]
        pairs.append(dict(wide_offset_bytes=[at * SECTOR for at in wide],
                          matched_offset_bytes=[at * SECTOR for at in matches],
                          same_sectors=prior == current,
                          added_sector_bytes=len(current - prior) * SECTOR,
                          missing_sector_bytes=len(prior - current) * SECTOR,
                          same_split_order=split == original,
                          paired_minus_control={k: rows[b][k]-rows[a][k] for k in rows[a]}))
    medians = {arm: {key: median(row[key] for row, name in zip(rows, ORDER, strict=True)
                                  if name == arm) for key in rows[0]} for arm in ARMS}
    return dict(order=list(ORDER), samples=rows, pairs=pairs, medians=medians,
                paired_128k_confirmed=all(p["same_sectors"] and p["matched_offset_bytes"]
                                          and p["wide_offset_bytes"] == p["matched_offset_bytes"] for p in pairs))


def main():
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--control-efi", required=True, type=Path)
    parser.add_argument("--updater-root", required=True, type=Path)
    args = parser.parse_args()
    if args.cpu_accelerator != "kvm" or args.out.exists() or args.efi.samefile(args.control_efi):
        parser.error("requires KVM, fresh output and two different EFI files")
    program = args.updater_root / identity.PARENT
    runs = []
    for i, arm in enumerate(ORDER):
        trial, pins = copy(args), {}
        trial.efi = args.control_efi if arm == "control" else args.efi
        trial.pkg = partial(tool.media, efi=trial.efi, program=program, pins=pins, first=tuple(COMMON))
        exercise = partial(tool.OFFLINE["trial"], app=identity.PARENT, program=program,
                           pins=pins, retain_resources=True, tool_trace=Trace)
        with tempfile.TemporaryDirectory() as temp:
            # Keep the first experimental recording, independent of timing.
            trial.out = args.out if i == 1 else Path(temp) / "capture"
            gui_fixture.run(trial, exercise, network=False, cpus=1, memory_mib=3072,
                            usb_boot=True, usb_read_proof=True)
            report = json.loads((trial.out / "results.json").read_text())
            report["arm"] = arm
            runs.append(report)
            print("offline helper reads", arm, sample(report, arm), flush=True)
    result = compare(runs)
    (args.out / "comparison.json").write_text(json.dumps(dict(result=result, runs=runs), indent=2) + "\n")
    print("offline helper medians", result["medians"], flush=True)
    if not result["paired_128k_confirmed"]:
        raise RuntimeError("no matched 128 KiB helper command in every pair, see comparison.json")


if __name__ == "__main__":
    main()
