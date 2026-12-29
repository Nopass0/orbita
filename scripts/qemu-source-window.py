#!/usr/bin/env python3
"""Launch an original Debian Weston file on a fresh private display in Orbita."""
from hashlib import sha256
import json
from pathlib import Path
import re
import runpy
import struct
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
LINK = runpy.run_path(str(HERE / "qemu-source-linked.py"))
PLAN = LINK["DRIVER"]
WAYLAND = runpy.run_path(str(HERE / "qemu-wayland-window.py"))
CLIENT = (31328, "381e550976bd0060e6d795bf82f35ca9625a15a3779401beb49ad218ed85b43c")
DONOR = (2381130, "78826294c06b31c337d7f4f543889aaa5adb0679f198e030b1f6511f43ecea6d")
FFI = (47576, "0bc1cabe06159a8b23a3770ae6bb344d0ec4dbabc2bfd7325a5af4337e687b17")
LIBWAYLAND = (77192, "4d1e71b1e9d5f2e4a7eb366a2ccbafc7d1bf17921915fec7007e05d249012dd1")
COMPONENTS = LINK["MODULES"][:2] + (
    ("ffi", "libffi.so.8.orbimg", b"libffi.so.8", FFI, "bad-ffi"),
    ("wayland", "libwayland-client.so.0.orbimg", b"libwayland-client.so.0", LIBWAYLAND, "bad-wayland"),
)
MODES = ("normal", "noexec", "bad-ffi", "bad-wayland")
NAME = WAYLAND["NAME"]


def fixture(root, program, system, mode, *, client=CLIENT):
    """Seed only the original client and the exact system module closure."""
    if mode not in MODES:
        raise ValueError("unknown source window fixture")
    files = {"old": LINK["input_file"](program, client)}
    donor = LINK["input_file"](system, DONOR)
    if donor[:16] != struct.pack("<8sII", b"ORBIMG\x05\x01", len(donor), 5):
        raise ValueError("unexpected system package")
    pos = 16
    for target, _, key, pin, refusal in (("", "", b"weston-simple-damage", (), ""), *COMPONENTS):
        width, size = struct.unpack_from("<II", donor, pos)
        pos += 8
        if donor[pos:pos + width] != key:
            raise ValueError("unexpected system package member")
        pos += width
        if target:
            payload = LINK["checked"](donor[pos:pos + size], pin)
            if mode == refusal:
                payload = payload[:-1] + bytes([payload[-1] ^ 1])
            files[target] = payload
        pos += size
    if pos != len(donor):
        raise ValueError("trailing system package data")
    for key, data in files.items():
        with (root / key).open("xb") as stream:
            stream.write(data)
    return files


def selected_tile(shot):
    """Locate the single highlighted tile after a literal find in a fresh 1080p Files window."""
    width, height, pixels = shot
    if (width, height) != (1920, 1080) or len(pixels) != width * height * 3:
        raise ValueError("expected the standard 1080p desktop")

    def accent(x, y):
        i = 3 * (y * width + x)
        r, g, b = pixels[i:i + 3]
        return 15 <= r <= 55 and 32 <= g <= 75 and 60 <= b <= 120 and g - r >= 8 and b - g >= 19

    matches = []
    # Probe both margins of each column, outside icons and most captions.
    # Never infer an index from the number of files or silently click twice.
    for x in (760, 889, 1018):
        # The edges of an Alpine.png thumbnail in another row can share
        # the accent color. A caption may interrupt a real selection.
        bands = []
        for y in range(290, 725):
            if accent(x - 45, y) and accent(x + 45, y):
                if not bands or y - bands[-1][-1] > 20:
                    bands.append([])
                bands[-1].append(y)
        for rows in bands:
            if 65 <= len(rows) <= 118 and rows[-1] - rows[0] <= 118:
                matches.append((x, rows[len(rows) // 2]))
    if len(matches) != 1:
        raise ValueError("Files has no unique full-size selection")
    return matches[0]


def from_explorer(qmp, serial, key, capture):
    """Open Files, find the unmodified home file and activate it with a real double-click."""
    from gui_fixture import gui, move_pointer, touch
    gui["wait_ready"](serial, "software", 180)
    move_pointer(qmp, 1770, 120)
    key("ctrl", "shift", "n")
    capture("files")
    key("ctrl", "f")
    key("ctrl", "a")
    for char in NAME:
        key("minus" if char == "-" else char)
    target = selected_tile(capture("files-selected"))
    before = serial.read_text(errors="replace")
    if any(line.startswith(("native:", "source-", "shell-clock:", "desktop: builtin terminal",
                            "desktop: files source", "desktop: load wayland")) for line in before.splitlines()):
        raise ValueError("unexpected shell or executable before the Files gesture")
    touch(qmp, *target, twice=True)
    return before


def check_boot(log, reader_profile, batched, rejected):
    if (reader_profile not in PLAN["PROFILES"] or rejected and batched
            or log.count("UEFI entry reached") != 1
            or any(word in log for word in (*WAYLAND["BAD"], "compat offloaded", "linux: command",
                                             "linux: Wayland file bytes=", "native: ORBIMG"))):
        raise ValueError("unexpected boot or command")


def admission(log, *, size, metadata, embedded, reader_profile, batched, rejected=False):
    """Verify one reader and one system-module closure before a private client's first frame."""
    check_boot(log, reader_profile, batched, rejected)
    records = [line for line in log.splitlines() if line.startswith(("native:", "source-"))]
    result = {}
    pid = None

    def take(pattern):
        found = re.fullmatch(pattern, records.pop(0)) if records else None
        if not found:
            raise ValueError("missing, duplicated or invalid source window marker")
        return tuple(map(int, found.groups()))

    if rejected:
        opened, refused = take(r"source-window: rejected stage=admission opened_us=([1-9]\d*) refused_us=([1-9]\d*)")
        if refused < opened:
            raise ValueError("invalid system refusal time")
        result.update(rejected_at_admission=True, system_refusal_us=refused - opened)
    reader, = take(r"native: Linux ring3 pid=([1-9]\d*) calls=7 exit=0 load_ms=\d+ run_ms=\d+ "
                   r"peak_threads=1 unknown=0")
    prepare, entered = take(rf"native: console entry pid={reader} reader=true prepare_us=(\d+) entering_us=([1-9]\d*)")
    if reader_profile in ("root", "both"):
        take(f"source-root: pid={reader} tables=3 supervisor_2m=8")
    begin, access, opening, reading, checking, ready = take(
        f"native: source reader_pid={reader} bytes={size} header_bytes=848 regions=4 "
        + r"begin_us=([1-9]\d*) access_us=(\d+) reader_open_us=(\d+) reader_run_us=(\d+) "
        + r"check_us=(\d+) ready_us=([1-9]\d*)")
    take(f"source-extra: pid={reader} bytes={metadata}")
    initial, free = take(rf"source-stack: pid={reader} committed_bytes=8192 initial_bytes=([1-9]\d*) free_bytes=([1-9]\d*)")
    if reader_profile in ("high", "both"):
        take(f"source-code: pid={reader} sparse_rx_bytes=4096")
    if embedded:
        take(f"source-reader: pid={reader} embedded_bytes=4080")
    if (initial % 16 or initial + free != 8192 or free < 5120
            or begin + access + opening + reading + checking != ready
            or not begin + access + opening <= entered - prepare <= entered <= ready - checking):
        raise ValueError("invalid reader clock or stack")
    result.update(reader_pid=reader, reader_calls=7, reader_input_bytes=848 + metadata, header_bytes=848,
                  metadata_bytes=metadata, source_begin_us=begin, access_us=access, reader_open_us=opening,
                  reader_run_us=reading, reader_prepare_us=prepare, reader_enter_us=entered,
                  check_us=checking, ready_us=ready)
    if not rejected:
        pid, opened, verified = take(
            r"source-window: pid=([1-9]\d*) system_bytes=2345560 opened_us=([1-9]\d*) verified_us=([1-9]\d*)")
        if batched:
            take(f"source-disk: pid={pid} requests=11 sectors=4656 callback_bytes=1806336")
            result.update(system_requests=11, system_sectors=4656, callback_bytes=1806336)
        frame, = take(r"source-window: frame_us=([1-9]\d*)")
        if reader == pid or not opened < verified <= frame:
            raise ValueError("invalid admission clock or PID")
        order = [log.index(marker) for marker in (
            "desktop: load wayland pid=", "native: Linux ring3 pid=", "source-window: pid=",
            "linux: Wayland mapped private root", "source-window: frame_us=",
            "linux: Wayland view presented ", "desktop: native window opened wayland pid=")]
        if order != sorted(order):
            raise ValueError("reordered display lifecycle")
        result.update(system_bytes=2345560, system_read_verify_us=verified - opened,
                      verified_to_frame_us=frame - verified, source_to_frame_us=frame - begin,
                      accepted_frame_us=frame)
    if records or opened < ready:
        raise ValueError("unexpected second launch or premature system access")
    return pid, result


def system_proof(root, verifier, files):
    """Reopen each component after the window exits. No guest path may name host files."""
    for target, name, _, _, _ in COMPONENTS:
        actual = subprocess.check_output(
            [verifier, "read", root / "disk.img", "/system/lib/x86-64/" + name], timeout=15)
        if actual != files[target]:
            raise ValueError("system component changed after boot")
    return [sha256(files[key]).hexdigest() for key, *_ in COMPONENTS]


def metrics(log, *, mode, embedded, reader_profile, batched, changed=0, files_gesture=False):
    """Tie the private reader to one display, one real client frame and its own Escape exit."""
    if mode not in MODES:
        raise ValueError("unknown source window mode")
    result = dict(mode=mode, program=NAME, program_bytes=CLIENT[0], program_sha256=CLIENT[1],
                  reader_profile=reader_profile, first_command=True)
    records = [line for line in log.splitlines() if line.startswith(("native:", "source-"))]
    events = [line for line in log.splitlines() if line.startswith("desktop: files source")]
    if not files_gesture and events:
        raise ValueError("unexpected Files activation during a shell launch")
    if files_gesture:
        status = {"normal": "queued", "noexec": "access"}.get(mode, "unavailable")
        event = re.fullmatch(
            rf"desktop: files source {status} pid=(\d+) request_us=([1-9]\d*)", events[0],
        ) if len(events) == 1 else None
        if not event or "desktop: builtin terminal" in log or "shell-clock:" in log:
            raise ValueError("expected one Files launch without a terminal or shell")
        selected_pid, request = map(int, event.groups())
        confirmed = log.index(events[0])
        if ((mode == "normal") != (selected_pid > 0)
                or any(log.index(line) > confirmed for line in records
                       if not line.startswith("source-window: frame_us="))):
            raise ValueError("Files gesture preceded source verification or had an invalid PID")
        result.update(launch_via="files", activation_us=request)
    if mode != "normal" and (changed or any(word in log for word in (
            "desktop: load wayland", "desktop: native window opened wayland",
            "desktop job wayland", "linux: Wayland"))):
        raise ValueError("rejected source acquired a desktop job")
    if mode == "noexec":
        check_boot(log, reader_profile, batched, True)
        if records:
            raise ValueError("non-executable command ran a reader")
        return dict(result, rejected_before_reader=True)

    pid, measurements = admission(log, size=CLIENT[0], metadata=981, embedded=embedded,
                                  reader_profile=reader_profile, batched=batched, rejected=mode != "normal")
    result.update(measurements)
    if files_gesture:
        begin = result["source_begin_us"]
        if request > begin:
            raise ValueError("reader ran before the Files gesture")
        result.update(activation_to_source_us=begin - request)
    if mode == "normal":
        row, = WAYLAND["check"](log, 1, NAME)
        keys = [line for line in log.splitlines() if line.startswith("linux: Wayland keyboard stop")]
        if (keys != ["linux: Wayland keyboard stop strokes=1"] or not .012 < changed <= 1
                or pid != row["pid"] or not log.index("desktop: native window opened wayland pid=")
                < log.index("linux: Wayland keyboard stop") < log.index("desktop job wayland exit=0 ")):
            raise ValueError("unconfirmed client activity, clock or process identity")
        if files_gesture:
            if pid != selected_pid or log.index(events[0]) > log.index("linux: Wayland mapped private root"):
                raise ValueError("wrong or delayed Files admission")
            result.update(activation_to_frame_us=result["accepted_frame_us"] - request)
        result.update(window=row, escape_strokes=1, changed_fraction=round(changed, 5))
    return result


def exercise(qmp, out, root, verifier, *, files, mode, embedded, reader_profile, batched, files_gesture=False,
             builtin_check=None, release_metrics=None):
    key, _, capture, persisted = WAYLAND["actions"](qmp, out, root, verifier, "source")
    if files_gesture:
        serial = root / "serial.log"
        before = from_explorer(qmp, serial, key, capture)
    else:
        command, capture, persisted, serial, before = PLAN["authorize"](
            qmp, out, root, verifier, check_renamed=False, first_command=True)
        command("bg --window ./" + NAME)

    def wait(marker):
        deadline = time.monotonic() + 150
        while time.monotonic() < deadline:
            log = serial.read_text(errors="replace")
            if any(word in log for word in WAYLAND["BAD"]):
                break
            if marker in log:
                return
            if "desktop job wayland exit=" in log:
                break
            time.sleep(.25)
        raise RuntimeError(f"missing {marker}, see the private serial log")

    ratio = 0
    if mode == "normal":
        wait("desktop: native window opened wayland pid=")
        first = capture("window-start")
        for n in range(1, 6):
            later = capture(f"window-frame-{n}")
            ratio = max(ratio, WAYLAND["changed"](first, later, (280, 100, 1640, 946)))
            if ratio > .012:
                break
        if ratio <= .012 or "desktop job wayland exit=" in serial.read_text(errors="replace"):
            raise ValueError("client did not animate before input")
        key("esc")
        wait("desktop job wayland exit=0 ")
        capture("window-closed")
    elif files_gesture:
        wait("desktop: files source ")
        capture("window-" + mode)
    else:
        command("echo $? > status")
        if persisted("status").strip() != b"1":
            raise ValueError("missing source window refusal")
        capture("window-" + mode)
    log = serial.read_text(errors="replace")
    if not log.startswith(before):
        raise ValueError("source window boot changed")
    if release_metrics:
        result = release_metrics(log, ratio)
    else:
        result = metrics(log, mode=mode, embedded=embedded, reader_profile=reader_profile,
                         batched=batched, changed=ratio, files_gesture=files_gesture)
    persisted(NAME, files["old"])
    if builtin_check:
        builtin_check(verifier, root / "disk.img")
        result.update(system_location="efi", program_bytes=len(files["old"]),
                      program_sha256=sha256(files["old"]).hexdigest(),
                      system_sha256=[sha256(files[k]).hexdigest() for k, *_ in COMPONENTS])
    else:
        result.update(system_sha256=system_proof(root, verifier, files))
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ORBITA_SOURCE_WINDOW_PASS", json.dumps(result), flush=True)


if __name__ == "__main__":
    from gui_fixture import arguments, run
    parser = arguments(__doc__)
    parser.add_argument("--program", type=Path, required=True, help="original Debian weston-simple-shm")
    parser.add_argument("--system", type=Path, required=True, help="pinned native weston-simple-damage.orbimg")
    parser.add_argument("--mode", choices=MODES, default="normal")
    parser.add_argument("--embedded", action="store_true", help="expect the embedded reader")
    parser.add_argument("--batched", action="store_true", help="check the test-source-disk counters")
    parser.add_argument("--files", action="store_true", help="double-click the real file in Files without a terminal")
    PLAN["reader_arguments"](parser)
    args = parser.parse_args()
    if args.batched and args.mode != "normal":
        parser.error("--batched requires a successful admission")
    PLAN["inspect"](args.pkg, embedded=args.embedded)
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp).resolve()
        files = fixture(directory, args.program, args.system, args.mode)
        seed = "seed-source-window-denied=" if args.mode == "noexec" else "seed-source-window="
        run(args, lambda *a: exercise(*a, files=files, mode=args.mode, embedded=args.embedded,
                                      reader_profile=args.reader_profile, batched=args.batched,
                                      files_gesture=args.files),
            cpus=1, seed=seed + str(directory))
