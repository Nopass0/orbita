"""Independent Debian reference boots, never an Orbita application result."""
import argparse
import base64
import io
import json
import os
import struct
from pathlib import Path
import subprocess
import tempfile

from PIL import Image
import discord_client as client
from . import core, guest, image, processes

MODES = ("default", "jitless")
FILES = ("files", "files_crashpad")
CORE = ("core", "core_jitless")
NODE = ("node", "node_jitless")
BUNDLED = ("bundled", "bundled_jitless")
SEEDED = CORE + NODE + BUNDLED
DEADLINE = 300


def layout(mode):
    if mode in BUNDLED:
        return "bundled"
    if mode in NODE:
        return "node"
    if mode in CORE:
        return "core"
    return "full" if mode in MODES else mode


def command(base, initrd, mode, accel):
    if mode not in MODES + FILES + SEEDED or accel not in ("kvm", "tcg"):
        raise ValueError("invalid reference mode")
    return [
        "qemu-system-x86_64", "-nodefaults", "-no-user-config", "-no-reboot",
        "-machine", "pc", "-accel", accel, "-cpu", "host" if accel == "kvm" else "max",
        "-smp", "2", "-m", "4096", "-display", "none", "-nic", "none", "-monitor", "none",
        "-serial", "stdio", "-kernel", str(base / "kernel"), "-initrd", str(initrd),
        "-append", f"quiet console=tty0 rdinit=/init panic=-1 reference_layout={layout(mode)}"
                   f" reference_jitless={int(mode not in ('default', 'core', 'node', 'bundled'))}",
    ]


def expand_table(table):
    """Decode only a complete table whose labels match this exact observer."""
    labels = list(guest.LOOKUPS)
    if (type(table) is not dict or table.keys() != {"columns", "rows"} or table["columns"] != labels
            or type(table["rows"]) is not dict or table["rows"].keys() != set(guest.TRACE_CALLS)):
        raise ValueError("invalid lookup dimensions")
    groups = {}
    for call, row in table["rows"].items():
        if type(row) is str and row in guest.TRACE_STATES and row != "observed":
            groups[call] = dict(status=row)
            continue
        if type(row) is not dict or row.keys() != {"counts"} or type(row["counts"]) is not str:
            raise ValueError("invalid lookup status")
        raw = base64.b64decode(row["counts"], validate=True)
        if len(raw) != 2 * len(labels) or base64.b64encode(raw).decode("ascii") != row["counts"]:
            raise ValueError("invalid lookup counts")
        values = struct.unpack(f"<{len(labels)}H", raw)
        counts = {key: n for key, n in zip(labels, values, strict=True) if n}
        groups[call] = dict(status="observed", attempts=counts)
    return groups


def process_samples(raw, report):
    """Require monotone counters and the milestones that the same guest observed."""
    def require(condition):
        if not condition:
            raise ValueError("invalid process observation")

    require(type(raw) is dict and raw.keys() == {"status", "samples"})
    status, samples = raw["status"], raw["samples"]
    require(type(status) is dict and status.keys() == processes.EVENTS.keys()
            and all(state in processes.STATES for state in status.values()))
    stages = {"armed": 0, "last": 0}
    for field in processes.FILES:
        if field in report["open_ms"]:
            stages[field] = report["open_ms"][field]
    if report["window_ms"] is not None:
        stages["window"] = report["window_ms"]
    require(type(samples) is dict and samples.keys() == stages.keys()
            and next(iter(samples)) == "armed" and next(reversed(samples)) == "last")
    active = {key for key, state in status.items() if state == "observed"}
    prior, end, result = {}, 0, {}
    for stage, row in samples.items():
        require(type(row) is list and len(row) == 3)
        start, stop, values = row
        require(type(start) is type(stop) is int and max(stages[stage], end) <= start <= stop <= report["observed_ms"]
                and type(values) is dict and values.keys() == active)
        item = result[stage] = dict(start_ms=start, end_ms=stop)
        end = stop
        for key, counts in values.items():
            labels = processes.EVENTS[key][1]
            require(type(counts) is list and len(counts) == len(labels)
                    and all(type(n) is int and prior.get((key, i), 0) <= n <= 65535
                            for i, n in enumerate(counts)))
            item[key] = dict(zip(labels, counts, strict=True))
            if key == "socket":
                require(item[key]["route"] <= item[key]["netlink"])
            prior.update({(key, i): n for i, n in enumerate(counts)})
    return dict(status=status, samples=result)


def checked(raw, mode):
    """Publish only bounded values from the fixed protocol and a decoded frame."""
    def require(condition):
        if not condition:
            raise ValueError("invalid Linux control receipt")

    require(len(raw) <= 2 * guest.LIMIT and raw.endswith(b"\n") and raw.count(b"\n") == 1)
    marker, data, frame = raw[:-1].split(b" ")
    require(marker == b"LINUX1" and len(data) <= 4096)
    fields = json.loads(base64.b64decode(data, validate=True))
    png = base64.b64decode(frame, validate=True)
    require(type(fields) is dict and len(png) <= guest.LIMIT)
    if fields.keys() == {"failure"}:
        require(fields["failure"] in ("isolation", "compositor", "watches", "profile", "observation") and not png)
        return fields, None
    if mode in FILES + SEEDED:
        require(fields.pop("layout", None) == layout(mode))
    launches = None
    if mode in FILES and "processes" in fields:
        launches = fields.pop("processes")
        require(type(launches) is dict)
    observed = None
    if mode in NODE + BUNDLED:
        require("module_table" in fields)
    if mode in SEEDED and "module_table" in fields:
        observed = expand_table(fields.pop("module_table"))
    elif mode in CORE and "module_lookups" in fields:
        # The older three-column receipt never included the extra calls.
        observed = fields.pop("module_lookups")
        require(type(observed) is dict and observed.keys() == set(guest.LEGACY_CALLS))
        for row in observed.values():
            require(type(row) is dict and row.get("status") in guest.TRACE_STATES)
            if row["status"] == "observed":
                require(row.keys() == {"status", "attempts"})
                counts = row["attempts"]
                require(type(counts) is dict and counts.keys() <= guest.LOOKUPS.keys())
                require(all(type(n) is int and 0 < n <= 65535 for n in counts.values()))
            else:
                require(row.keys() == {"status"})
    require(fields.keys() == {"jitless", "open_ms", "present_ms", "window_ms", "frame_ms",
                              "observed_ms", "exit_code"})
    require(mode in MODES + FILES + SEEDED and fields["jitless"] is (mode not in ("default", "core", "node", "bundled")))
    if observed is not None:
        fields["module_lookups"] = observed
    end = fields["observed_ms"]
    require(type(end) is int and 0 <= end <= DEADLINE * 1000)
    status = fields["exit_code"]
    require(status is None or type(status) is int and -127 <= status <= 255)
    watches = guest.watched(layout(mode))
    for key, allowed in (("open_ms", watches), ("present_ms", guest.PROFILE)):
        group = fields[key]
        require(type(group) is dict and group.keys() <= set(allowed))
        require(all(type(t) is int and 0 <= t <= end for t in group.values()))
    require("program" in fields["open_ms"])
    require(not fields["open_ms"].keys() & set(guest.OMIT[layout(mode)]))
    profile = fields["present_ms"]
    require(not profile or "configuration" in profile)
    require(not (profile.keys() - {"configuration"}) or "profile" in profile)
    window, captured = fields["window_ms"], fields["frame_ms"]
    limit = min(end, guest.WAIT * 1000)
    require(window is None or type(window) is int and 0 <= window <= limit)
    require((captured is not None) == bool(png))
    require(captured is None or type(captured) is int and window is not None and window <= captured <= limit)
    if launches is not None:
        fields["processes"] = process_samples(launches, fields)
    if not png:
        return fields, None
    with Image.open(io.BytesIO(png), formats=("PNG",)) as picture:
        require(16 <= picture.width <= 800 and 16 <= picture.height <= 600)
        rgb = picture.convert("RGB")
        require(any(hi - lo >= 24 for lo, hi in rgb.getextrema()))
        # Drop all ancillary chunks before exporting the compositor pixels.
        cleaned = io.BytesIO()
        rgb.info.clear()
        rgb.save(cleaned, format="PNG")
        return fields, cleaned.getvalue()


def boot(base, initrd, mode, out):
    accel = "kvm" if os.access("/dev/kvm", os.R_OK | os.W_OK) else "tcg"
    picture = None
    try:
        proc = subprocess.run(command(base, initrd, mode, accel), timeout=DEADLINE, check=True,
                              env={"PATH": "/usr/bin:/bin", "LANG": "C"},
                              stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdout=subprocess.PIPE)
        data, picture = checked(proc.stdout, mode)
    except subprocess.TimeoutExpired:
        data = {"failure": "deadline"}
    except (OSError, subprocess.SubprocessError, ValueError, TypeError):
        data = {"failure": "boot_or_receipt"}
    report = dict(scope="linux_reference_only", version=client.VERSION, sha256=client.SHA256,
                  accelerator=accel, mode=mode, nic=False, **data)
    if mode in SEEDED:
        report["profile_seed"] = dict(module=core.MODULE, version=1, sha256=core.SHA256)
    if mode in NODE + BUNDLED:
        report["resource_module_sha256"] = core.SHA256
    if picture:
        (out / (mode + ".png")).write_bytes(picture)
    (out / (mode + ".json")).write_text(json.dumps(report, indent=2) + "\n")
    return "failure" not in report


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("base", type=Path)
    parser.add_argument("output", type=Path)
    comparison = parser.add_mutually_exclusive_group()
    comparison.add_argument("--files", action="store_true")
    comparison.add_argument("--core", action="store_true")
    comparison.add_argument("--compare-node", action="store_true")
    comparison.add_argument("--compare-resources", action="store_true")
    args = parser.parse_args()
    if args.compare_resources:
        modes = CORE + BUNDLED
    elif args.compare_node:
        modes = CORE + NODE
    else:
        modes = FILES if args.files else CORE if args.core else MODES
    args.output.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        images = image.prepare(Path(tmp), args.base, map(layout, modes))
        results = [boot(args.base, images[layout(mode)], mode, args.output) for mode in modes]
        if not all(results):
            raise SystemExit("incomplete Linux reference")


if __name__ == "__main__":
    main()
