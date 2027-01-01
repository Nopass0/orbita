"""Measure a pinned signed Telegram FOSS APK in fresh, offline x86-64 Phone boots."""
import argparse
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile

import phone_apk_ci

ROOT = Path(__file__).resolve().parent
PROBE = runpy.run_path(str(ROOT / "qemu-apk-prologue.py"))
CASES = {
    "two": (2, ("--stream-launch", "--check-scan", "--check-input")),
    "four": (4, ("--stream-launch", "--check-parallel-hashes")),
    "providers": (3, ("--contract", "19", "--providers")),
}
STREAM = ("card", "digest", "linked", "providers-1", "reopened", "providers-2", "unlinked")
CONTRACT = ("ordinary", "providers")


def command(name, apk, raw):
    """Only the accelerator, standard guest tools and the pinned source can be used."""
    cpus, flags = CASES[name]
    script = "qemu-apk-contract.py" if name == "providers" else "qemu-apk-prologue.py"
    return [sys.executable, "-B", str(ROOT / script), "--cpu-accelerator", "kvm",
            "--pkg", "target/phone-pkg.img", "--cpus", str(cpus),
            "--out", str(raw), "--apk", str(apk), *flags]


def read_case(name, raw):
    """The command already validates the DEX trace. Check the measurement scope again."""
    contract = name == "providers"
    report = raw / ("contract.json" if contract else "stream.json")
    if report.is_symlink() or not report.is_file() or report.stat().st_size > 65536:
        raise ValueError("missing or invalid Phone result")
    data = json.loads(report.read_bytes())
    if (data["architecture"] != "x86_64" or data["file_sha256"] != PROBE["APK"][2]
            or data["activity"] is not False):
        raise ValueError("different Phone, input file, or Activity outcome")
    if contract:
        times = [data["ordinary_guest_open_ms"]]
    else:
        cpus = CASES[name][0]
        if (data["dex_files"] != 6 or data["apk_bytes"] != PROBE["APK"][1]
                or data["guest_scan"]["online_workers"] != cpus - 1):
            raise ValueError("mismatched APK scan")
        times = data["guest_open_ms"]
        if type(times) is not list or len(times) != 2:
            raise ValueError("need two launches from one registration")
    if any(type(x) is not int or not 0 <= x < 2**63 for x in times):
        raise ValueError("bad guest clock")
    return data


def save(raw, dest, names):
    """Export only named screenshots, excluding disk images, APK bytes and serial logs."""
    for frame in names:
        data = phone_apk_ci.png(raw / (frame + ".ppm"), 1_500_000)
        (dest / (frame + ".png")).write_bytes(data)


def check_native(apk):
    """Execute the pinned native test separately. Never count an empty test filter."""
    name = "storage::prologue::file::tests::host::pinned_provider_native_execution"
    cmd = ["cargo", "test", "--locked", "--lib", "-p", "orbita-apk", "--features",
           "startup-probe-usb", "--", name, "--exact", "--ignored", "--test-threads=1"]
    result = subprocess.run(cmd, check=True, cwd=ROOT.parent, text=True, timeout=900,
                            env=dict(os.environ, ORBITA_TELEGRAM_FOSS_APK=str(apk.resolve(strict=True))),
                            stdout=subprocess.PIPE)
    if result.stdout.splitlines().count(f"test {name} ... ok") != 1:
        raise ValueError("pinned native host test did not run exactly once")
    print("PHONE_FOSS_HOST_PASS", flush=True)


def validate_capture(movie):
    """Accept a single silent video with decoded portrait frames and a bounded duration."""
    if movie.is_symlink() or not movie.is_file() or not 0 < movie.stat().st_size <= 48 << 20:
        raise ValueError("missing or oversized Phone movie")
    cmd = ["ffprobe", "-v", "error", "-count_frames", "-show_entries",
           "stream=codec_type,codec_name,width,height,avg_frame_rate,nb_read_frames",
           "-of", "json", str(movie)]
    streams = json.loads(subprocess.run(cmd, check=True, capture_output=True, timeout=120).stdout)["streams"]
    expected = dict(codec_type="video", codec_name="h264", width=480, height=1040, avg_frame_rate="4/1")
    if len(streams) != 1:
        raise ValueError("unexpected stream count")
    frames = streams[0].pop("nb_read_frames", "")
    if (streams[0] != expected or not isinstance(frames, str) or not frames.isdecimal()
            or not 4 <= int(frames) <= 2400):
        raise ValueError("unexpected Phone video format or length")


def trace_identity(data):
    return tuple(data[k] for k in ("code_bytes", "calls", "steps", "attach_api"))


def video_run(apk, work, out, expected):
    """No recording or transcoding is run alongside the three measurement boots."""
    raw = work / "replay"
    subprocess.run(command("four", apk, raw) + ["--record-stream"], check=True, timeout=900)
    if trace_identity(read_case("four", raw)) != expected:
        raise ValueError("recording changed the executed path")
    movie = raw / "navigation.mp4"
    validate_capture(movie)
    target = out / "recording"
    target.mkdir()
    with movie.open("rb") as src, (target / "open.mp4").open("xb") as dest:
        shutil.copyfileobj(src, dest)
    print("PHONE_FOSS_REPLAY_PASS", flush=True)


def run(out, *, host=False, record=False):
    out.mkdir(parents=True)
    with tempfile.TemporaryDirectory(prefix="orbita-phone-foss-") as folder:
        work = Path(folder)
        apk = work / "release.apk"
        PROBE["release"]["materialize"](PROBE["APK"], apk, None, True)
        if host:
            check_native(apk)
        expected = None
        for name, (cpus, _) in CASES.items():
            raw = work / name
            dest = out / name
            dest.mkdir()
            try:
                subprocess.run(command(name, apk, raw), check=True, timeout=900)
                data = read_case(name, raw)
                if name != "providers":
                    trace = trace_identity(data)
                    if expected is not None and trace != expected:
                        raise ValueError("parallel scan changed the executed path")
                    expected = trace
                save(raw, dest, CONTRACT if name == "providers" else STREAM)
            except (subprocess.SubprocessError, OSError, KeyError, ValueError):
                save(raw, dest, (s for s in ("failure", "timeout") if (raw / (s + ".ppm")).is_file()))
                raise
            report = {"cpus": cpus, "accelerator": "kvm", "network": False, "guest": data}
            (dest / "report.json").write_text(json.dumps(report, indent=2) + "\n")
            print(f"PHONE_FOSS_STAGE_PASS {name} cpus={cpus} activity=false", flush=True)
        if record:
            video_run(apk, work, out, expected)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--download", required=True, action="store_true", help="obtain the pinned upstream APK")
    parser.add_argument("--check-native", action="store_true",
                        help="first run the pinned x86-64 host test with a test service return")
    parser.add_argument("--record", action="store_true",
                        help="make a fourth, separately recorded KVM boot after the measurements")
    args = parser.parse_args()
    run(Path("target/phone-foss"), host=args.check_native, record=args.record)
