"""Match the completed private reader to the actual USB launch and its first accepted frame."""
from hashlib import sha256
import json
import re
from statistics import median

import desktop_usb
import desktop_usb_fat as fat
import desktop_usb_profile as profile
import frame_timing


TAG = "usb-reader:"
ROW = re.compile(TAG + r" pid=([1-9][0-9]{0,9}) reader_pid=([1-9][0-9]{0,9}) tables=3")
POLICIES = ("compact-profile", "compact-reader")
SAMPLES = tuple(f"{rank}-{policy}" for rank in fat.RANKS
                for policy in (POLICIES[::-1] if rank == "second" else POLICIES))


def check(proof, guest):
    if (type(proof) is not dict or set(proof) != {"pid", "reader_pid", "tables"}
            or any(type(n) is not int for n in proof.values())
            or not 0 < proof["reader_pid"] < proof["pid"] < 1 << 31
            or proof["tables"] != 3 or not guest or proof["pid"] != guest["pid"]):
        raise ValueError("unmatched private reader")
    return proof


def read(before, running, guest, *, expected, final=None):
    if final is None:
        final = running
    if (TAG in before or not running.startswith(before) or not final.startswith(running)
            or final.count(TAG) != int(expected) or running.count(TAG) != int(expected)):
        raise ValueError("missing, early, late or repeated private reader record")
    if not expected:
        return None
    marks = [line for line in running[len(before):].splitlines() if line.startswith((profile.TAG, TAG))]
    if (len(marks) != 2 or not (start := profile.ROW.fullmatch(marks[0]))
            or dict(zip(profile.FIELDS, map(int, start.groups()), strict=True)) != guest
            or running.endswith(marks[1]) or not (match := ROW.fullmatch(marks[1]))):
        raise ValueError("private reader must follow exactly one complete launch record")
    return check(dict(pid=int(match[1]), reader_pid=int(match[2]), tables=3), guest)


def deltas(rows, policies, fields):
    if set(rows) != set(policies) or any(len(group) != 3 for group in rows.values()):
        raise ValueError("expected three matched reader pairs")
    control, trial = (rows[p] for p in policies)
    differences = [{k: y[k] - x[k] for k in fields} for x, y in zip(control, trial, strict=True)]
    return dict(medians={p: {k: median(v[k] for v in group) for k in fields}
                         for p, group in rows.items()},
                paired_changes=differences,
                paired_median={k: median(pair[k] for pair in differences) for k in fields})


def compact(root, control, trial, program, name, pin, system_bytes):
    if program.name != name or (program.stat().st_size, sha256(program.read_bytes()).hexdigest()) != pin:
        raise ValueError("unexpected original input")
    images = {p: (efi.stat().st_size, sha256(efi.read_bytes()).hexdigest())
              for p, efi in zip(POLICIES, (control, trial), strict=True)}
    if images[POLICIES[0]][1] == images[POLICIES[1]][1]:
        raise ValueError("reader comparison requires two distinct kernels")
    rows, starts = ({p: [] for p in POLICIES} for _ in range(2))
    geometry, proofs, frames = None, [], {}
    for sample in SAMPLES:
        policy = sample.partition("-")[2]
        data = json.loads((root / sample / "results.json").read_text())
        pins = {"/EFI/BOOT/BOOTX64.EFI": images[policy], "/programs/" + name: pin}
        observations = fat.observations(data, sample, pins, desktop_usb.SECTORS)
        frames[sample] = fat.frame_bounds(data)
        if geometry is not None and data["fat32"] != geometry:
            raise ValueError("FAT layout differs between reader trials")
        geometry = data["fat32"]
        guest = profile.check(data.get("guest_start"), data["pid"], 0, system_bytes)
        if policy == "compact-reader":
            proofs.append(check(data.get("private_reader"), guest))
        elif "private_reader" in data:
            raise ValueError("private reader in control")
        rows[policy].append(observations)
        starts[policy].append(guest)
    return dict(order=SAMPLES, efi_sha256={p: image[1] for p, image in images.items()},
                program_sha256=pin[1], fat32=geometry, private_readers=proofs, measurements=rows,
                host_and_device=deltas(rows, POLICIES, tuple(rows[POLICIES[0]][0])),
                guest_starts=starts, guest_us=deltas(starts, POLICIES, profile.DURATIONS),
                **frame_timing.comparison(frames))
