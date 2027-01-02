#!/usr/bin/env python3
"""Open an unchanged W64DevKit program from Files on a new test volume.

The reader utilities take one input. uuidgen requests OS randomness. Copy the
displayed text into the guest editor, save, and inspect the volume.
No command, installation, executable conversion or host execution.
"""
from hashlib import sha256
import json
from pathlib import Path
import re
import runpy
from tempfile import TemporaryDirectory

from gui_fixture import actions, arguments, changed, gui, move_pointer, run, touch

HERE = Path(__file__).resolve().parent
UPSTREAM = runpy.run_path(str(HERE / "qemu-compat-upstream.py"))
WINDOW = runpy.run_path(str(HERE / "qemu-compat-window.py"))
require = WINDOW["require"]
MANUAL_SHA = "5a905a200dd11cf01814d87f7fb2319bd3745623e05e7d429800419954da6ecb"
INPUTS = {"nroff": ("0-vimtutor.1", "-man"), "xxd": ("0-sample.bin", "-p -u -c 8")}
UUIDGEN = ("uuidgen.exe", 21656, "68ca3aea338f1942051b30ca98c2260ffc6fac6e6bac42a686310059ee461e0a")
OUTPUT = "zzout.txt"
EMPTY = b"Ready\n"


def verified(path, length, digest):
    if path.is_symlink() or not path.is_file() or path.stat().st_size != length:
        raise ValueError(f"expected an original W64DevKit 2.12.1 file: {path}")
    with path.open("rb") as stream:
        data = stream.read(length + 1)
    if len(data) != length or sha256(data).hexdigest() != digest:
        raise ValueError(f"unexpected W64DevKit input: {path}")
    return data


def prepare(work, program, profile, manual):
    if (profile == "nroff") != (manual is not None):
        raise ValueError("--manual is required for nroff only")
    if profile == "uuidgen":
        name, size, digest = UUIDGEN
        code = verified(program, size, digest)
        (work / name).write_bytes(code)
        (work / OUTPUT).write_bytes(EMPTY)
        print("Files inputs", name, digest, flush=True)
        return name, code, None
    name, size, digest = UPSTREAM["WINDOWS"][profile]
    code = verified(program, size, digest)
    data = (verified(manual, 1058, MANUAL_SHA) if profile == "nroff"
            else UPSTREAM["XXD_BINARY"])
    filename, _ = INPUTS[profile]
    for file, content in [(name, code), (filename, data), (OUTPUT, EMPTY)]:
        (work / file).write_bytes(content)
    print("Files inputs", name, digest, filename, sha256(data).hexdigest(), flush=True)
    return name, code, data


def uuid_output(data, previous=None):
    # The editor preserves the initial LF style of zzout.txt. The executable
    # emits CRLF, and paste converts those line breaks to the document style.
    count = 1 if previous is None else 4
    expected = data.lower() if count == 1 else data.upper()
    require(data == expected and len(data) == count * 37 and data.endswith(b"\n"),
            "wrong UUID count, case or line endings")
    values = data[:-1].lower().split(b"\n")
    require(len(values) == count and len(set(values)) == count and
            all(re.fullmatch(rb"[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}", v)
                for v in values), "expected distinct RFC variant v4 UUIDs")
    if previous is not None:
        uuid_output(previous)
        require(previous[:-1] not in values, "repeated UUID from the other run")


def first_uuid(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size != 37:
        raise ValueError("expected uuid.txt from the first uuidgen run")
    with path.open("rb") as source:
        data = source.read(38)
    uuid_output(data)
    return data


def process(log, *, complete=False, uuid_count=0):
    WINDOW["check_document_boot"](log)
    events = [line for line in log.splitlines()
              if line.startswith(("desktop: builtin terminal", "native:", "shell-clock:", "win32: random"))]
    require("compat offloaded to AP worker" not in log, "unexpected interpreter")
    if not complete:
        require(not events, f"ran before approval {events!r}")
        return
    if uuid_count:
        # The original utility switches to its own clock fallback if resolution
        # or the fill fails. Validate the actual native call before any output.
        source = re.findall(r"^Orbita OS: TLS entropy from ([^\r\n]+)", log, re.M)
        require(len(source) == 1 and source[0] in ("UEFI RNG", "RDSEED", "RDRAND", "virtio-rng PCI"),
                "missing system random source")
        slot = {1: 7, 4: 11}[uuid_count]
        require(events and events[0] == f"win32: random call={slot} ok=true",
                f"missing successful native random fill {events!r}")
        events = events[1:]
    require(len(events) == 1, f"expected one process and no terminal {events!r}")
    match = re.fullmatch(r"native: Windows ring3 pid=([1-9]\d*) calls=([1-9]\d*) exit=0 "
                         r"load_ms=\d+ run_ms=\d+ peak_threads=1 unknown=0", events[0])
    require(match, f"expected successful native Win64 process {events!r}")
    if uuid_count:
        require(int(match[2]) == slot + 4, "unexpected calls after random fill")
    return tuple(map(int, match.groups()))


def verify_output(profile, data):
    if profile == "xxd":
        require(UPSTREAM["verify"](data, "columns", "xxd"), "wrong hex dump or line boundaries")
        return
    text = b" ".join(data.split())
    require(800 < len(data) < 2400 and b"\x1b" not in data and b".TH " not in data,
            "expected a formatted manual in plain text")
    phrases = (b"VIMTUTOR(1)", b"NAME", b"start the Vim tutor on a scratch copy", b"SYNOPSIS",
               b"DESCRIPTION", b"original is never changed", b"OPTIONS", b"ENVIRONMENT",
               b"NOTES", b"SEE ALSO", b"VIMTUTOR(1)")
    position = 0
    for phrase in phrases:
        start = text.find(phrase, position)
        require(start >= 0, f"missing or misplaced manual entry {phrase!r}")
        position = start + len(phrase)


def input_profile(log, pid):
    """Measure the GUI event, adjacent process, output layout and its exact submitted frame."""
    fields = ("window", "sequence", "poll_us", "release_us", "approval_frame_us", "approved_us",
              "frame_us", "begin_us", "ready_us", "drawn_us", "submitted_us")
    records = [line for line in log.splitlines()
               if line.startswith(("win-input:", "native: Windows ring3"))]
    require(len(records) == 2 and records[0].startswith(f"native: Windows ring3 pid={pid} "),
            "expected one reviewed Win64 process followed by its first output frame")
    pattern = "win-input: " + " ".join(key + r"=([0-9]{1,20})" for key in fields)
    match = re.fullmatch(pattern, records[1])
    require(match, f"unexpected presentation record {records[1]!r}")
    values = list(map(int, match.groups()))
    require(all(value < 1 << 64 for value in values) and values[1] < (1 << 64) - 1
            and values[2] > 0 and values[2:] == sorted(values[2:]) and values[4] < values[6],
            "invalid Win64 input or presentation order")
    result = dict(zip(fields, values))
    result.update(pid=pid,
                  release_to_present_us=result["submitted_us"] - result["release_us"],
                  release_to_call_us=result["begin_us"] - result["release_us"],
                  call_us=result["ready_us"] - result["begin_us"],
                  return_to_present_us=result["submitted_us"] - result["ready_us"])
    return result


def raster_profile(log, timing, cpus):
    """Match damage and AP raster phases to one observed output, without interval averages."""
    require(cpus in (2, 4), "expected a two- or four-CPU guest")
    records = [line for line in log.splitlines()
               if line.startswith(("win-input:", "win-raster:", "Orbita OS: smp AP bring-up ",
                                   "Orbita OS: gui first frame "))]
    require(len(records) == 4 and
            records[0] == f"Orbita OS: smp AP bring-up started_cpus={cpus} firmware_aps={cpus - 1}" and
            records[1] == "Orbita OS: gui first frame (software) async AP" and
            records[2].startswith("win-input: "), "expected one firmware topology and one matching AP output")
    keys = ("window", "sequence", "frame_us", "recorded_us", "queued_us", "start_us", "prepared_us",
            "painted_us", "finished_us", "copying_us", "copied_us", "submitted_us", "width", "height",
            "workers", "items", "regions", "pixels", "copies", "copy_pixels")
    parts = records[3].split(" area=")
    match = re.fullmatch("win-raster: " + " ".join(key + r"=([0-9]{1,20})" for key in keys), parts[0])
    require(match, "incomplete AP raster record")
    result = dict(zip(keys, map(int, match.groups())))
    require(max(result.values()) < 1 << 64 and all(result[key] == timing[key]
            for key in ("window", "sequence", "frame_us", "submitted_us")),
            "wrong approval or output frame")
    phases = ["drawn_us", *keys[3:12]]
    stamps = [timing["drawn_us"], *(result[k] for k in phases[1:])]
    require(stamps == sorted(stamps), "invalid AP raster times")
    width, height = result["width"], result["height"]
    require((width, height) == (1920, 1080) and 1 <= result["workers"] < cpus and result["items"] > 0,
            "invalid AP surface or painters")
    require(1 <= result["regions"] == len(parts) - 1 <= 12, "invalid AP region count")
    areas = []
    for region in parts[1:]:
        require(re.fullmatch(r"[0-9]{1,10}(?:,[0-9]{1,10}){3}", region), "invalid AP region")
        x, y, w, h = map(int, region.split(","))
        require(w > 0 and h > 0 and x + w <= width and y + h <= height, "outside AP surface")
        areas.append([x, y, w, h])
    extra = result["copies"] - result["regions"]
    pixels = sum(w * h for _, _, w, h in areas)
    require(0 <= extra <= 2 and pixels == result["pixels"] and
            pixels + extra <= result["copy_pixels"] <= pixels + extra * width * height,
            "inconsistent raster or copy area")
    names = ("finish_layout", "pending", "queue", "prepare", "paint", "cursor", "await_display",
             "copy", "after_copy")
    durations = {name + "_us": end - start for name, start, end in zip(names, stamps, stamps[1:])}
    require(sum(durations.values()) == timing["submitted_us"] - timing["drawn_us"], "incomplete phases")
    result.update(pid=timing["pid"], cpus=cpus, areas=areas, durations=durations)
    return result


def root_profile(log, pid, mode):
    """One private Win64 image uses three tables and no low overlay."""
    require(mode in ("sdk", "private"), "unknown page-table policy")
    rows = [line for line in log.splitlines() if line.startswith(("v2-stack:", "v2-root:"))]
    require(len(rows) == (2 if mode == "private" else 1), f"unexpected root records {rows!r}")
    stack = re.fullmatch(rf"v2-stack: pid={pid} initial_bytes=32768 committed_bytes=(\d+) "
                         r"faults=(\d+) install_us=(\d+) setup_us=(\d+)", rows[0])
    require(stack, f"missing stack record for selected Win64 process {rows!r}")
    committed, faults, install, setup = map(int, stack.groups())
    require(32768 <= committed <= 2097152 and committed % 32768 == 0
            and faults < committed // 32768 and install <= setup, "unexpected stack measurements")
    tables = None
    if mode == "private":
        require(rows[1] == f"v2-root: pid={pid} tables=3 supervisor_2m=8 fixed=0",
                f"unexpected private Win64 mapping {rows[1]!r}")
        tables = dict(owned=3, supervisor_2m=8, fixed=False)
    return dict(mode=mode, pid=pid, tables=tables, stack_bytes=committed,
                stack_faults=faults, install_us=install, setup_us=setup)


def page_profile(log, pid, mode):
    """Require the same initial stack and one isolated Win64 image on both builds."""
    require(mode in ("eager", "demand"), "unknown data page policy")
    rows = [line for line in log.splitlines() if line.startswith(("v2-stack:", "win32-bss:"))]
    require(len(rows) == (2 if mode == "demand" else 1), f"unexpected page records {rows!r}")
    stack = re.fullmatch(r"v2-stack: pid=(\d+) initial_bytes=32768 committed_bytes=32768 "
                         r"faults=0 install_us=(\d+) setup_us=(\d+)", rows[0])
    require(stack and int(stack[1]) == pid and int(stack[2]) <= int(stack[3]),
            f"wrong process, stack geometry or timing {rows!r}")
    report = dict(mode=mode, pid=pid, stack_bytes=32768, install_us=int(stack[2]),
                  setup_us=int(stack[3]), bss=None)
    if mode == "demand":
        # uuidgen.exe from this exact archive has a 2 MiB zero-only section at
        # RVA 0x5000. Its leading 63 groups fit entirely in the first leaf table.
        row = re.fullmatch(r"win32-bss: pid=(\d+) bytes=2097152 initial_bytes=32768 "
                           r"committed_bytes=(\d+) faults=(\d+)", rows[1])
        require(row and int(row[1]) == pid, f"unexpected zero section {rows[1]!r}")
        committed, faults = int(row[2]), int(row[3])
        require(32768 < committed < 2097152 and committed % 32768 == 0
                and 0 < faults <= committed // 32768 - 1, "unexpected resident groups")
        report["bss"] = dict(bytes=2097152, initial_bytes=32768,
                             committed_bytes=committed, faults=faults)
    return report


def exercise(qmp, out, root, verifier, *, profile, inputs, previous=None,
             pages=None, root_mode=None, input_frame=False, raster_cpus=None):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "stock")
    name, code, data = inputs
    if profile == "uuidgen":
        filename, flags = None, "" if previous is None else "-c -n4"
        uuid_count = 1 if previous is None else 4
    else:
        filename, flags = INPUTS[profile]
        uuid_count = 0
    gui["wait_ready"](serial, "software", 120)

    def check(complete=False):
        log = serial.read_text(errors="replace")
        if (pages or root_mode or input_frame or raster_cpus) and not complete:
            require(not any(marker in log for marker in ("v2-stack:", "win32-bss:", "v2-root:", "win-input:", "win-raster:")),
                    "unexpected page records before approval")
        return process(log, complete=complete, uuid_count=uuid_count)

    def settle():
        gui["wait_for_gui_cycles"](serial, 2)

    def type_text(text):
        def send(*codes, hold):
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](text, send)

    def select(text, shot):
        key("ctrl", "f")
        key("ctrl", "a")
        type_text(text)
        capture(shot)
        key("ret")

    check()
    move_pointer(qmp, 1770, 120)
    key("ctrl", "shift", "n")
    capture("files")
    select(name, "selected")
    review = capture("review")
    check()
    typed = review
    if flags:
        touch(qmp, 910, 641)
        type_text(flags)
        typed = capture("arguments")
        require(changed(review, typed, (635, 622, 1228, 663)) > 0.001, "missing arguments")
    approval = typed
    if filename is not None:
        touch(qmp, 1158, 700)
        picker = capture("input")
        require(changed(typed, picker, (632, 380, 1232, 726)) > 0.02, "no input picker")
        # The fixed '0-' prefix places this file first on the new test volume.
        touch(qmp, 865, 462)
        approval = capture("approval")
        require(changed(typed, approval, (635, 674, 1228, 726)) > 0.002, "missing stdin caption")
    check()
    touch(qmp, 1024, 755)
    result = capture("result")
    pid, calls = check(complete=True)
    require(changed(approval, result, (635, 380, 1230, 727)) > 0.02, "no result card")
    # Paste the transcript only into a pre-existing text document.
    # The Files title bar is exposed above the second window.
    touch(qmp, 960, 755)
    settle()
    touch(qmp, 568, 249)
    settle()
    select(OUTPUT, "target")
    capture("editor")
    key("ctrl", "a")
    key("ctrl", "v")
    settle()
    synced = gui["disk_sync_count"](serial)
    key("ctrl", "s")
    gui["wait_for_disk_sync"](serial, synced, timeout=70)
    capture("saved")
    output = persisted(OUTPUT)
    if uuid_count:
        uuid_output(output, previous)
    else:
        verify_output(profile, output)
        require(persisted(filename) == data, "stdin document changed")
    require(persisted(name) == code, "original executable changed")
    require(check(complete=True) == (pid, calls), "unexpected second process")
    WINDOW["verify_guest"](serial)
    if input_frame or raster_cpus:
        log = serial.read_text(errors="replace")
        timing = input_profile(log, pid)
        if raster_cpus:
            cost = raster_profile(log, timing, raster_cpus)
            with (out / "win-raster.json").open("x", encoding="utf-8") as report:
                json.dump(cost, report, indent=2)
                report.write("\n")
            print("FILES_WIN_RASTER_PASS", cost, flush=True)
        with (out / "win-input.json").open("x", encoding="utf-8") as report:
            json.dump(timing, report, indent=2)
            report.write("\n")
        print("FILES_WIN_INPUT_PASS", timing, flush=True)
    if root_mode:
        mapping = root_profile(serial.read_text(errors="replace"), pid, root_mode)
        with (out / "win-root.json").open("x", encoding="utf-8") as report:
            json.dump(mapping, report, indent=2)
            report.write("\n")
        print("FILES_WIN_ROOT_PASS", mapping, flush=True)
    if pages:
        stats = page_profile(serial.read_text(errors="replace"), pid, pages)
        with (out / "uuid-pages.json").open("x", encoding="utf-8") as report:
            json.dump(stats, report, indent=2)
            report.write("\n")
        print("FILES_WIN_PAGES_PASS", stats, flush=True)
    if uuid_count:
        with (out / "uuid.txt").open("xb") as report:
            report.write(output)
    print("FILES_STOCK_WIN64_PASS", name, pid, calls, sha256(output).hexdigest(), flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--nroff", type=Path, help="original W64DevKit nroff.exe")
    target.add_argument("--xxd", type=Path, help="original W64DevKit xxd.exe")
    target.add_argument("--uuidgen", type=Path, help="original W64DevKit uuidgen.exe")
    parser.add_argument("--input-frame", action="store_true",
                        help="require the test-win-input release-to-presentation timing")
    parser.add_argument("--input-raster", type=int, choices=(2, 4), metavar="CPUS",
                        help="require input timing and test-win-raster phases on 2 or 4 CPUs")
    parser.add_argument("--win-root", choices=("sdk", "private"),
                        help="require the baseline or private page-table profile on any Win64 command")
    parser.add_argument("--uuid-pages", choices=("eager", "demand"),
                        help="compare test-v2-stack and test-win-bss on the original UUID Generator")
    parser.add_argument("--uuid-after", type=Path, help="compare -c -n4 with the first run's uuid.txt")
    parser.add_argument("--manual", type=Path, help="W64DevKit share/man/man1/vimtutor.1")
    args = parser.parse_args()
    if args.uuid_pages and not args.uuidgen:
        parser.error("--uuid-pages requires --uuidgen")
    if args.uuid_after and not args.uuidgen:
        parser.error("--uuid-after requires --uuidgen")
    previous = first_uuid(args.uuid_after) if args.uuid_after else None
    profile = "uuidgen" if args.uuidgen else "nroff" if args.nroff else "xxd"
    with TemporaryDirectory(prefix="orbita-files-") as temp:
        work = Path(temp).resolve()
        inputs = prepare(work, args.nroff or args.xxd or args.uuidgen, profile, args.manual)
        run(args, lambda *a: exercise(*a, profile=profile, inputs=inputs,
                                      previous=previous, pages=args.uuid_pages,
                                      root_mode=args.win_root, input_frame=args.input_frame,
                                      raster_cpus=args.input_raster),
            cpus=args.input_raster or 2, seed=f"seed-files-{profile}={work}")
