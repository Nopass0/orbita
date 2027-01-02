"""Two clean Debian reference boots, never an Orbita application result."""
import argparse
import base64
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile

from PIL import Image
import discord_client as client
from . import guest, image

MODES = ("default", "jitless")
DEADLINE = 300


def command(base, initrd, mode, accel):
    if mode not in MODES or accel not in ("kvm", "tcg"):
        raise ValueError("invalid reference mode")
    return [
        "qemu-system-x86_64", "-nodefaults", "-no-user-config", "-no-reboot",
        "-machine", "pc", "-accel", accel, "-cpu", "host" if accel == "kvm" else "max",
        "-smp", "2", "-m", "4096", "-display", "none", "-nic", "none", "-monitor", "none",
        "-serial", "stdio", "-kernel", str(base / "kernel"), "-initrd", str(initrd),
        "-append", "quiet console=tty0 rdinit=/init panic=-1 reference_jitless=" + str(int(mode == "jitless")),
    ]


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
    require(fields.keys() == {"jitless", "open_ms", "present_ms", "window_ms", "frame_ms",
                              "observed_ms", "exit_code"})
    require(mode in MODES and fields["jitless"] is (mode == "jitless"))
    end = fields["observed_ms"]
    require(type(end) is int and 0 <= end <= DEADLINE * 1000)
    status = fields["exit_code"]
    require(status is None or type(status) is int and -127 <= status <= 255)
    for key, allowed in (("open_ms", guest.WATCH), ("present_ms", guest.PROFILE)):
        group = fields[key]
        require(type(group) is dict and group.keys() <= set(allowed))
        require(all(type(t) is int and 0 <= t <= end for t in group.values()))
    require("program" in fields["open_ms"])
    profile = fields["present_ms"]
    require(not profile or "configuration" in profile)
    require(not (profile.keys() - {"configuration"}) or "profile" in profile)
    window, captured = fields["window_ms"], fields["frame_ms"]
    limit = min(end, guest.WAIT * 1000)
    require(window is None or type(window) is int and 0 <= window <= limit)
    require((captured is not None) == bool(png))
    require(captured is None or type(captured) is int and window is not None and window <= captured <= limit)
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
    if picture:
        (out / (mode + ".png")).write_bytes(picture)
    (out / (mode + ".json")).write_text(json.dumps(report, indent=2) + "\n")
    return "failure" not in report


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("base", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        initrd = image.prepare(Path(tmp), args.base)
        results = [boot(args.base, initrd, mode, args.output) for mode in MODES]
        if not all(results):
            raise SystemExit("incomplete Linux reference")


if __name__ == "__main__":
    main()
