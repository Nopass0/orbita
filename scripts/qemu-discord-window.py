#!/usr/bin/env python3
"""Verify only the official Discord launcher in an offline Orbita guest.

The DEB does not contain the desktop client. No update payload, credentials,
host profile, special launcher arguments or network interface are provided.
"""
import hashlib
import json
from pathlib import Path
import re
import runpy
import subprocess
import time

from gui_fixture import actions, arguments, gui, run
import discord_setup as setup
import upstream_apps as apps
from window_read import file_read

# Share the Wayland counter grammar, guest file reader and fault categories.
# Do not run a browser, its --version check or its navigation scenario.
shared = runpy.run_path(str(Path(__file__).with_name("qemu-chromium-window.py")))
JOB, STATS = shared["JOB"], shared["STATS"]
MAPPED = shared["MAPPED"].replace("chromium", "discord")
LAUNCH = "bg --window discord"
PRESENT = re.compile(r"^linux: Wayland view presented (\d+)x(\d+) elapsed_ms=(\d+)\r?$", re.M)


def verify_input(item):
    """Bind the disk to the import result of this run, before boot."""
    release, inspection = item["download"], item["inspection"]
    package, output = inspection["package"], inspection["output"]
    selected = apps.discord_selection(inspection["inventory"])
    if (item.get("app") != "discord" or item.get("launched") is not False or "failure" in item
            or release.get("bytes") != apps.DISCORD_SIZE or release.get("sha256") != apps.DISCORD_SHA256
            or package.get("Package") != "discord" or package.get("Version") != apps.DISCORD_VERSION
            or package.get("Architecture") != "amd64" or package.get("sha256") != apps.DISCORD_SHA256
            or inspection.get("scope") != "launcher" or inspection.get("program") != apps.DISCORD_PROGRAM
            or inspection.get("requested_dlopen") != list(apps.DISCORD_DLOPEN)
            or (inspection.get("requested_resources"), inspection.get("requested_helpers")) != selected
            or inspection.get("status") != "verified_image"
            or inspection.get("missing_files") != [] or inspection.get("missing_libraries") != []
            or Path(output["file"]).name != "discord.orbimg"
            or type(output["bytes"]) is not int or not 128 <= output["bytes"] <= apps.LIMIT
            or not re.fullmatch("[0-9a-f]{64}", output["sha256"])):
        raise ValueError("expected the pinned Discord launcher import")
    return output["bytes"], output["sha256"]


def verify_stream(stream, size, digest):
    header = stream.read(128)
    if (len(header) != 128 or header[:8] != b"ORBIMG\x05\x01"
            or int.from_bytes(header[8:12], "little") != size):
        raise ValueError("unexpected command image")
    total, sha = len(header), hashlib.sha256(header)
    while chunk := stream.read(min(65536, size - total + 1)):
        total += len(chunk)
        if total > size:
            raise ValueError("oversize command")
        sha.update(chunk)
    if total != size or sha.hexdigest() != digest:
        raise ValueError("incomplete or different launcher image")


def inspect_disk(pkg, report):
    size, digest = verify_input(json.loads(report.read_bytes()))
    listing = subprocess.check_output(["mdir", "-b", "-i", pkg, "::/pkg/"], text=True, timeout=15)
    files = [Path(row).name.lower() for row in listing.splitlines()]
    if files.count("discord.orbimg") != 1 or "elf.orbpkg" in files:
        raise ValueError("missing, ambiguous or unsupported package disk")
    with subprocess.Popen(["mcopy", "-i", pkg, "::/pkg/discord.orbimg", "-"],
                          stdout=subprocess.PIPE) as proc:
        verify_stream(proc.stdout, size, digest)
        if proc.wait(timeout=15):
            raise ValueError("cannot read the launcher image")
    return dict(bytes=size, sha256=digest)


def scanout(before, shown, width, height, closed=None):
    """Require changed, nonuniform client content away from the OS caption."""
    for image in (before, shown, closed):
        if image is not None and (image[:2] != (1920, 1080) or len(image[2]) != 1920 * 1080 * 3):
            return dict(visible=False)
    x = min(300, width // 3)
    y = min(180, height // 3)
    if x < 32 or y < 24:
        return dict(visible=False)
    edits = restored = 0
    cells = set()
    for row in range(540 - y, 540 + y, 2):
        for col in range(960 - x, 960 + x, 2):
            i = (row * 1920 + col) * 3
            pixel = shown[2][i:i + 3]
            original = before[2][i:i + 3]
            if sum(abs(a - b) for a, b in zip(original, pixel)) < 52:
                continue
            edits += 1
            if closed:
                after = closed[2][i:i + 3]
                if (sum(abs(a - b) for a, b in zip(after, pixel)) >= 52
                        and sum(abs(a - b) for a, b in zip(after, original)) < 52):
                    restored += 1
            for step in (6, 1920 * 6):
                other = shown[2][i + step:i + step + 3]
                if sum(abs(a - b) for a, b in zip(other, pixel)) >= 125:
                    cells.add((col // 16, row // 16))
                    break
    fraction = edits / (x * y)
    return dict(visible=fraction > .12 and len(cells) >= 6,
                changed_fraction=round(fraction, 5), contrast_cells=len(cells),
                closed_fraction=round(restored / max(1, edits), 5))


# A loader message is controlled by a guest process. Never publish even a
# plausible-looking file name from that message. Match only known SONAMEs
# in a normal loader error and return our own constants.
LIBRARY_NAMES = (
    "libc.so.6", "libdl.so.2", "libgcc_s.so.1", "libm.so.6", "libpthread.so.0",
    "ld-linux-x86-64.so.2", "libstdc++.so.6", "librt.so.1", "libatomic.so.1",
    "libX11.so.6", "libX11-xcb.so.1", "libxcb.so.1", "libXcursor.so.1",
    "libgtk-3.so.0", "libgtk-4.so.1", "libgdk-3.so.0", "libglib-2.0.so.0",
    "libgobject-2.0.so.0", "libgio-2.0.so.0", "libgdk_pixbuf-2.0.so.0",
    "libnotify.so.4", "libcairo.so.2", "libpango-1.0.so.0", "libasound.so.2",
    "libwayland-client.so.0", "libxkbcommon.so.0", "libdbus-1.so.3", "libudev.so.1",
    "libsecret-1.so.0", "libcurl.so.4", "libssl.so.3", "libcrypto.so.3", "libnss3.so",
    "libGL.so.1", "libEGL.so.1", "libvulkan.so.1", "libgbm.so.1", "libdrm.so.2",
    "libz.so.1", "libzstd.so.1", "libarchive.so.13", "libfontconfig.so.1",
)


def loader_detail(body):
    """Classify a matching job's bounded stderr without retaining an excerpt."""
    cause = "unknown"
    for fragment, label in ((b"no such file or directory", "not_found"),
                             (b"permission denied", "denied"),
                             (b"failed to map segment", "mapping"),
                             (b"cannot allocate memory", "memory"),
                             (b"wrong elf class", "architecture"),
                             (b"undefined symbol", "symbol")):
        if fragment in body:
            cause = label
            break
    hits = {name for name in LIBRARY_NAMES
            if re.search(rb"(?:^|[ /:])" + re.escape(name.lower().encode()) +
                         rb": (?:cannot open shared object|failed to map segment|wrong elf class)", body)}
    return dict(soname=next(iter(hits)) if len(hits) == 1 else "unknown",
                cause=cause, updater=b"updater_bootstrap:" in body)


def diagnostic(log, data, *, proof=None):
    """Only export fixed error categories, never stderr or a child path."""
    jobs, lines = list(JOB.finditer(log)), data.splitlines()
    if (len(jobs) != 1 or int(jobs[0][2]) == 0 or not 1 < len(lines) <= 9
            or lines[-1] != jobs[0][1].encode() or not all(x.startswith(b"stderr  ") for x in lines[:-1])):
        return None
    body = b" ".join(lines[:-1]).lower()
    for label, pattern in (
        ("library", rb"loading shared libraries|cannot open shared object"),
        ("configuration", rb"launcher\.conf"),
        ("updater", rb"updater_bootstrap"),
        ("display", rb"wayland|cannot open display|failed to initialize gtk"),
        ("network", rb"network is unreachable|dns error|failed to resolve|failed to download"),
        ("permission", rb"permission denied|read-only file system"),
        ("missing_file", rb"no such file or directory"),
    ):
        if re.search(pattern, body):
            if proof is not None and label == "library":
                proof["loader"] = loader_detail(body)
            return label
    return "unclassified"


def check(log, proof):
    row = dict(proof, scope="launcher", full_client_verified=False, passed=False,
               window_shown=False, stage="boot")

    def fail(reason):
        return dict(row, reason=reason)

    def counters(entry):
        return dict(zip(shared["wayland"]["FIELDS"], map(int, entry.groups()[1:])))

    if not proof.get("image"):
        return fail("unverified_image")
    if (log.count("UEFI entry reached") != 1 or any(term in log for term in shared["FATAL"])
            or "native: ORBIMG command " in log):
        return fail("boot_or_execution_path")
    if not proof.get("launch_verified"):
        return fail("launch_not_verified")
    row["stage"] = "command"
    load = re.search(r"^desktop: load wayland pid=([1-9]\d*) mapping\+image=\d+ms sdk_pages=0\r?$", log, re.M)
    if not load or log.count("desktop: load wayland ") != 1:
        return fail("job_not_admitted")
    row["stage"] = "admitted"
    mapped = re.search("^" + re.escape(MAPPED) + r"(\d+)\r?$", log, re.M)
    job = JOB.search(log)
    mount = re.search(r"^desktop: native window opened wayland pid=(\d+) mount_ms=\d+\r?$", log, re.M)
    if (log.count(shared["EXIT"]) != int(bool(job)) or job and job[4] != load[1]
            or log.count(shared["OPEN"]) != int(bool(mount)) or mount and mount[1] != load[1]):
        return fail("job_identity")
    if job:
        row.update(exit=int(job[2]), slices=int(job[3]))
    stopped = re.search(r"^linux: Wayland stopped: ([^\r\n]+)", log, re.M)
    if stopped:
        row["runtime_category"] = next((v for k, v in shared["RUNTIME_ERRORS"].items()
                                        if stopped[1].startswith(k)), "unclassified")
    if not mapped or mapped.start() <= load.end() or log.count("linux: Wayland mapped ") != 1:
        return fail("private_image_not_mapped")
    try:
        row["file_read"] = file_read(log, load.end(), mapped.start(),
                                     expected=proof["image"]["bytes"], required=True)
        pages = shared["window_pages"](log)
        if pages is not None:
            row["window_pages"] = pages
    except ValueError:
        return fail("invalid_image_read")
    row.update(shared["faults"](log, mapped, job), stage="mapped", mapped_ms=int(mapped[1]))
    row["missing"] = [dict(nr=int(n), calls=int(c)) for n, c in re.findall(
        r"^linux: Wayland stop missing nr=(\d+) calls=(\d+)\r?$", log, re.M)]
    stats = list(STATS.finditer(log))
    if stats:
        row.update(counters(stats[-1]))
    if any(m.start() > mapped.end() and counters(m)["clients"] for m in stats):
        row["stage"] = "connected"
    initial = [m for m in stats if m[1] == "first"]
    final = [m for m in stats if m[1] == "stop"]
    present = PRESENT.search(log)
    if not present:
        return fail("exit_before_surface" if job else "timeout_before_surface")
    if (not mount or log.count("linux: Wayland view presented ") != 1 or len(initial) != 1
            or not mapped.end() < present.start() < initial[0].start() < mount.start()):
        return fail("unconfirmed_surface")
    width, height, first_ms = map(int, present.groups())
    start = counters(initial[0])
    if (not 96 <= width <= 4096 or not 72 <= height <= 4096 or not start["clients"]
            or not start["calls"] or start["frames"] != 1
            or not 0 < first_ms <= start["elapsed_ms"] or row["mapped_ms"] > first_ms):
        return fail("invalid_surface")
    row.update(stage="presented", width=width, height=height, first_ms=first_ms)
    pixels = proof.get("scanout", {})
    if not pixels.get("visible"):
        return fail("no_visible_content")
    row.update(stage="visible", window_shown=True)
    if "setup_actions" in proof and not proof.get("close_sent"):
        return fail("incomplete_retry_cancel")
    if not proof.get("close_sent") or not job or job[2] != "0" or not row["slices"] or stopped:
        return fail("launcher_not_closed")
    records = list(shared["wayland"]["ROW"].finditer(log))
    timeline = [counters(m) for m in stats]
    cumulative = ("elapsed_ms", "calls", "timers", "frames", "releases")
    if (len(final) != 1 or len(records) != 1 or records[0].start() != final[0].start()
            or log.count("linux: Wayland first elapsed_ms=") != 1
            or log.count("linux: Wayland stop elapsed_ms=") != 1
            or not mount.end() < final[0].start() < job.start() or stats[-1] is not final[0]
            or stats[0].start() <= mapped.end() or any(m["errors"] for m in timeline)
            or any(a[key] > b[key] for a, b in zip(timeline, timeline[1:]) for key in cumulative)):
        return fail("invalid_window_counters")
    costs = list(shared["wayland"]["COSTS"].finditer(log))
    if (len(costs) != 1 or log.count("linux: Wayland frame costs stop ") != 1
            or not final[0].end() < costs[0].start() < job.start()):
        return fail("unconfirmed_frame_copy")
    cost = {k: int(v) for k, v in zip(shared["wayland"]["COST_FIELDS"], costs[0].groups()) if v is not None}
    row["render"] = cost
    if (not cost["turns"] or cost["commits"] < row["frames"] or cost["bytes"] < 4 * width * height
            or cost["reused"] > row["frames"] or cost["replaced"] > cost["commits"]
            or not 0 < cost.get("copied_bytes", 0) <= cost["bytes"]
            or cost["partial_commits"] >= cost["commits"]
            or bool(cost["partial_commits"]) != (cost["copied_bytes"] < cost["bytes"])):
        return fail("unconfirmed_frame_copy")
    if pixels.get("closed_fraction", 0) <= .25:
        return fail("screen_unchanged_on_close")
    row["stage"] = "closed"
    if row.get("invalid_child_faults") or row["child_faults"] or row["user_faults"]:
        return fail("process_fault")
    if row["missing"] or any(m["enosys"] for m in timeline):
        return fail("missing_syscalls")
    if "fixture_error" in row:
        return fail("fixture_failure")
    if "setup_actions" in proof:
        if not setup.confirmed(log, row, start, mount.end(), final[0].start()):
            return fail("unconfirmed_retry_cancel")
        return dict(row, passed=True, reason="launcher_retry_cancel_verified")
    return dict(row, passed=True, reason="launcher_window_verified")


def exercise(qmp, out, root, verifier, proof):
    serial = root / "serial.log"
    key, _, capture, _ = actions(qmp, out, root, verifier, "discord")

    def send(*codes, hold):
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes], **{"hold-time": hold})

    def command(line):
        gui["type_console_text"](line, send)
        key("ret")

    def result(line, name):
        previous = gui["disk_sync_count"](serial)
        command(line)
        return shared["persisted_result"](serial, root, previous, name, 100)

    def wait(marker, timeout):
        until = time.monotonic() + timeout
        while True:
            log = serial.read_text(errors="replace")
            if (marker in log or JOB.search(log) or any(term in log for term in shared["FATAL"])
                    or time.monotonic() >= until):
                return log
            time.sleep(.25)

    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    if result(f"echo {LAUNCH} > launch", "launch") != LAUNCH.encode():
        return
    proof["launch_verified"] = True
    before = capture("terminal")
    command("sh launch")
    log = wait(shared["OPEN"], 300)
    if shared["OPEN"] in log and (present := PRESENT.search(log)) and not JOB.search(log):
        width, height = int(present[1]), int(present[2])
        for _ in range(3):
            shown = capture("window")
            log = serial.read_text(errors="replace")
            if JOB.search(log):
                break
            proof["scanout"] = scanout(before, shown, width, height)
            if proof["scanout"]["visible"] and ("setup_actions" not in proof
                                                or setup.locate(shown) is not None):
                break
        if not JOB.search(log):
            if "setup_actions" in proof:
                def stopped(data):
                    return JOB.search(data) or any(term in data for term in shared["FATAL"])

                if ((width, height) != (960, 600) or not proof["scanout"]["visible"]
                        or not setup.request(qmp, capture, lambda: serial.read_text(errors="replace"),
                                             wait, stopped, shown, proof["setup_actions"])):
                    return
            else:
                key("alt", "f4")
            proof["close_sent"] = True
            log = wait(shared["EXIT"], 90)
            if JOB.search(log):
                proof["scanout"] = scanout(before, shown, width, height, capture("closed"))
    else:
        capture("stopped")
    if (job := JOB.search(log)) and job[2] != "0":
        category = diagnostic(log, result("jobs > reason", "reason"), proof=proof)
        if category:
            proof["stderr_category"] = category


def main(opts):
    out = opts.out.resolve()
    if out.exists():
        raise FileExistsError("use a new output directory")
    proof = dict(version=apps.DISCORD_VERSION, network="offline", accelerator=opts.cpu_accelerator)
    if getattr(opts, "retry_cancel", False):
        proof["setup_actions"] = []
    try:
        proof["image"] = inspect_disk(opts.pkg, opts.report)

        def scenario(qmp, out, root, verifier):
            gui["wait_ready"](root / "serial.log", "software", 300)
            if not opts.record_window and "setup_actions" not in proof:
                return exercise(qmp, out, root, verifier, proof)
            from web_recording import recording
            with recording(qmp, out, gui["read_ppm"]) as channel:
                exercise(channel, out, root, verifier, proof)
            proof["recorded"] = not channel.truncated and (out / "navigation.mp4").stat().st_size > 0

        run(opts, scenario, cpus=1, network=False, desktop_mode=(1920, 1080, 2048))
    except (OSError, TypeError, KeyError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        proof["fixture_error"] = type(error).__name__
    serial = out / "serial.log"
    report = check(serial.read_text(errors="replace") if serial.exists() else "", proof)
    out.mkdir(parents=True, exist_ok=True)
    (out / "results.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report), flush=True)
    print("ORBITA_DISCORD_LAUNCHER_" + ("PASS" if report["passed"] else "FAIL"), flush=True)
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--report", type=Path, required=True, help="same-run bootstrap import report")
    parser.add_argument("--record-window", action="store_true")
    parser.add_argument("--retry-cancel", action="store_true",
                        help="record a manual Retry, wait for the offline pause and press Cancel")
    raise SystemExit(main(parser.parse_args()))
