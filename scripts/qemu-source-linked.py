#!/usr/bin/env python3
"""Exercise unchanged GNU Hello or dd with independent system components on a disposable OrbitaFS volume."""
from hashlib import sha256
import json
from pathlib import Path
import re
import runpy
import struct
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
DRIVER = runpy.run_path(str(HERE / "qemu-source-plan.py"))
PROGRAM = (35544, "bfda3fef063414535d116a04689caf300568e0691318bcf255f932930508311b")
DD = (76272, "77df5e24d6c8bb5e1736d1e21eb5b25699ba5215a797ee029fcf234a637c1619")
DATA = b"Orbita linked copy\n" + bytes(range(256)) * 20
# A different installed application supplies only the two system components.
# Its own main never enters the test volume.
SYSTEM = (2268456, "aa96bf1dad7bb89846fd4fa33de199daf1932af6ecc640be016bca9fe2caf02d")
LOADER = (225576, "44ef4855974518de0d724cbb73363d110cae78f959f8167f60d9379aebbac30a")
LIBC = (1995216, "f46620555bc36dbc5dbbfc838379a935ddb16bddd8bfb90bb1417ead67651631")
OUTPUT = b"Hello, world!\n"
MODES = ("normal", "bad-loader", "bad-libc")


def checked(data, pin):
    if (len(data), sha256(data).hexdigest()) != pin:
        raise ValueError("wrong pinned command or system component")
    return data


def input_file(path, pin):
    if not path.is_file() or path.is_symlink():
        raise ValueError("expected a regular local fixture")
    with path.open("rb") as stream:
        return checked(stream.read(pin[0] + 1), pin)


def fixture(root, program, system, mode, *, dd=False):
    """Only copy the original command. A separate package supplies system files."""
    if mode not in MODES:
        raise ValueError("unknown test mode")
    original = input_file(program, DD if dd else PROGRAM)
    raw = input_file(system, SYSTEM)
    if raw[:16] != struct.pack("<8sII", b"ORBIMG\x05\x01", SYSTEM[0], 3):
        raise ValueError("unexpected system component source")
    cursor = 16
    members = []
    for name in (b"cat", b"ld-linux-x86-64.so.2", b"libc.so.6"):
        n, size = struct.unpack_from("<II", raw, cursor)
        cursor += 8
        if raw[cursor:cursor + n] != name:
            raise ValueError("unexpected native component")
        cursor += n
        members.append(raw[cursor:cursor + size])
        cursor += size
    if cursor != len(raw):
        raise ValueError("trailing system bytes")
    loader = checked(members[1], LOADER)
    libc = checked(members[2], LIBC)
    if mode == "bad-loader":
        loader = loader[:-1] + bytes([loader[-1] ^ 1])
    if mode == "bad-libc":
        libc = libc[:-1] + bytes([libc[-1] ^ 1])
    for name, data in (("old", original), ("ld-orbita", loader), ("libc", libc)):
        with (root / name).open("xb") as f:
            f.write(data)
    if dd:
        with (root / "sample").open("xb") as f:
            f.write(DATA)
    return original, loader, libc


def metrics(serial, *, embedded, reader_profile, mode, dd=False, batched=False):
    """Validate the actual single-use reader, command and clock domains."""
    if mode not in MODES or reader_profile not in DRIVER["PROFILES"] or batched and mode != "normal":
        raise ValueError("unexpected linked test profile")
    if any(s in serial for s in ("PANIC:", "Exception Type", "compat offloaded", "desktop: load elf")):
        raise ValueError("unexpected launch or failure")
    records = [s for s in serial.splitlines() if s.startswith(("native:", "source-", "linux: command"))]

    def take(pattern):
        match = re.fullmatch(pattern, records.pop(0)) if records else None
        if not match:
            raise ValueError("missing, reordered or inconsistent linked marker")
        return tuple(map(int, match.groups()))

    reader, = take(r"native: Linux ring3 pid=([1-9]\d*) calls=9 exit=0 load_ms=\d+ run_ms=\d+ "
                   r"peak_threads=1 unknown=0")
    reader_prepare, reader_enter = take(
        f"native: console entry pid={reader} reader=true " + r"prepare_us=(\d+) entering_us=([1-9]\d*)")
    program, extra, stdout = (DD, 710, b"") if dd else (PROGRAM, 646, OUTPUT)
    result = dict(mode=mode, command="dd" if dd else "hello", program_sha256=program[1],
                  program_bytes=program[0], reader_profile=reader_profile,
                  header_bytes=848, metadata_bytes=extra, reader_input_bytes=848 + extra,
                  reader_prepare_us=reader_prepare, reader_enter_us=reader_enter)
    if mode == "normal":
        pid, calls = take(rf"native: linked command pid=([1-9]\d*) bytes={program[0]} sdk=0 network=offline "
                          rf"exit=0 calls=([1-9]\d*) timers=\d+ enosys=0 stdout={len(stdout)} stderr=0 elapsed_ms=\d+")
        prepare_ms, run_ms = take(f"linux: command pid={pid} " + r"prepare_ms=(\d+) run_ms=(\d+)")
        prepare, = take(f"native: command mapped pid={pid} " + r"prepare_us=([1-9]\d*)")
        finished, = take(f"native: command finished pid={pid} " + r"end_us=([1-9]\d*)")
        if records and records[0].startswith("linux: command"):
            local, = take(f"linux: command pid={pid} " + r"local_calls=([1-9]\d*)")
            if local > calls:
                raise ValueError("impossible local call count")
        opened, verified, mapped = take(
            f"source-linked: pid={pid} system_bytes={LOADER[0] + LIBC[0]} "
            + r"opened_us=([1-9]\d*) verified_us=([1-9]\d*) mapped_us=([1-9]\d*)")
        if batched:
            # These fixtures have consecutive chains with 504 payload bytes
            # per sector. One loader batch and eight libc batches. The first
            # seven full libc payloads are hashed in subsequent callbacks.
            take(f"source-disk: pid={pid} requests=9 sectors=4407 callback_bytes=1806336")
            result.update(system_requests=9, system_sectors=4407, callback_bytes=1806336)
        if pid == reader or prepare_ms != prepare // 1000 or not opened < verified <= mapped <= finished:
            raise ValueError("invalid command, system read or elapsed time")
        result.update(command_calls=calls, command_prepare_us=prepare, command_run_ms=run_ms,
                      system_bytes=LOADER[0] + LIBC[0], system_read_verify_us=verified - opened,
                      mapping_us=mapped - verified, mapped_us=mapped, finished_us=finished,
                      stdout_sha256=sha256(stdout).hexdigest(), stdout_bytes=len(stdout),
                      command_exit_code=0, unsupported_calls=0)
    else:
        pid, opened, refused = take(
            r"source-linked: rejected pid=([1-9]\d*) stage=admission opened_us=([1-9]\d*) refused_us=([1-9]\d*)")
        if pid == reader or opened > refused:
            raise ValueError("invalid system admission refusal")
        result.update(rejected_at_admission=True, system_refusal_us=refused - opened)
    if reader_profile in ("root", "both"):
        take(f"source-root: pid={reader} tables=3 supervisor_2m=8")
    begin, access, opening, reading, checking, ready = take(
        f"native: source reader_pid={reader} bytes={program[0]} header_bytes=848 regions=4 "
        + r"begin_us=([1-9]\d*) access_us=(\d+) reader_open_us=(\d+) reader_run_us=(\d+) "
        + r"check_us=(\d+) ready_us=([1-9]\d*)")
    take(f"source-extra: pid={reader} bytes={extra}")
    initial, free = take(f"source-stack: pid={reader} committed_bytes=8192 "
                         + r"initial_bytes=([1-9]\d*) free_bytes=([1-9]\d*)")
    if reader_profile in ("high", "both"):
        take(f"source-code: pid={reader} sparse_rx_bytes=4096")
    if embedded:
        take(f"source-reader: pid={reader} embedded_bytes=2537")
    if (records or ready > opened or initial % 16 or initial + free != 8192 or free < 5120
            or begin + access + opening + reading + checking != ready
            or not begin + access + opening <= reader_enter - reader_prepare <= reader_enter <= ready - checking):
        raise ValueError("inconsistent linked reader evidence")
    result.update(source_begin_us=begin, access_us=access, reader_open_us=opening, reader_run_us=reading,
                  check_us=checking, ready_us=ready, reader_stack_bytes=8192, reader_free_bytes=free)
    if mode == "normal":
        if not ready <= opened < finished:
            raise ValueError("system open precedes source reauthorization")
        # mapped_us is sampled after all mappings, immediately before the
        # runtime checks its remaining budget. It is not an app/GUI timestamp.
        result.update(source_to_mapped_us=mapped - begin, source_to_finish_us=finished - begin)
    return result


def exercise(qmp, out, root, verifier, *, files, embedded, reader_profile, mode, dd=False, batched=False):
    command, capture, persisted, serial, before = DRIVER["authorize"](
        qmp, out, root, verifier, check_renamed=False)
    # dd itself opens the source and destination, with no shell redirection.
    command("./old if=sample of=clone status=none" if dd else "./old > answer")
    command("echo $? > status")
    status = persisted("status").strip()
    if status != (b"0" if mode == "normal" else b"1"):
        raise ValueError("wrong shell status")
    if dd:
        persisted("sample", DATA)
        if mode == "normal":
            persisted("clone", DATA)
        else:
            listing = subprocess.check_output([verifier, "list", root / "disk.img", "/home/user"], timeout=5)
            if b"clone" in listing.split(b"\0"):
                raise ValueError("rejected command modified the guest desktop")
    elif mode == "normal":
        persisted("answer", OUTPUT)
    persisted("old", files[0])
    for name, expected in zip(("ld-orbita.orbimg", "libc.so.6.orbimg"), files[1:]):
        actual = subprocess.check_output(
            [verifier, "read", root / "disk.img", "/system/lib/x86-64/" + name], timeout=15)
        if actual != expected:
            raise ValueError("system file changed")
    command("cat answer" if mode == "normal" and not dd else "cat status")
    capture(("linked-dd-" if dd else "linked-") + mode)
    serial_text = serial.read_text(errors="replace")
    if not serial_text.startswith(before) or serial_text.count("UEFI entry reached") != 1:
        raise ValueError("linked operation spans two boots")
    result = metrics(serial_text[len(before):], embedded=embedded, reader_profile=reader_profile,
                     mode=mode, dd=dd, batched=batched)
    if dd and mode == "normal":
        result.update(copied_bytes=len(DATA), copy_sha256=sha256(DATA).hexdigest())
    result.update(shell_status=int(status), system_sha256=[sha256(v).hexdigest() for v in files[1:]])
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ORBITA_SOURCE_LINKED_PASS", json.dumps(result), flush=True)


if __name__ == "__main__":
    from gui_fixture import arguments, run
    parser = arguments(__doc__)
    parser.add_argument("--program", type=Path, required=True, help="pinned raw x86-64 GNU Hello or dd")
    parser.add_argument("--dd", action="store_true", help="use dd to create and write a new guest file")
    parser.add_argument("--system", type=Path, required=True, help="pinned native cat.orbimg supplying only ld and libc")
    parser.add_argument("--mode", choices=MODES, default="normal")
    parser.add_argument("--embedded", action="store_true", help="require built-in user reader and mode-only fixture")
    parser.add_argument("--batched", action="store_true", help="require the test-source-disk AHCI counters")
    DRIVER["reader_arguments"](parser)
    args = parser.parse_args()
    if args.batched and args.mode != "normal":
        parser.error("--batched requires a complete system read")
    DRIVER["inspect"](args.pkg, embedded=args.embedded)
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp).resolve()
        files = fixture(directory, args.program, args.system, args.mode, dd=args.dd)
        run(args, lambda *a: exercise(*a, files=files, mode=args.mode, embedded=args.embedded,
                                      reader_profile=args.reader_profile, dd=args.dd, batched=args.batched),
            cpus=1, seed=("seed-source-linked-dd=" if args.dd else "seed-source-linked=") + str(directory))
