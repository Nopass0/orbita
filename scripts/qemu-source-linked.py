#!/usr/bin/env python3
"""Exercise unchanged GNU Hello, dd, bc or the local SIGTRAP fixture with independent system components on a disposable OrbitaFS volume."""
from hashlib import sha256
import json
from pathlib import Path
from typing import NamedTuple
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
BC = (97048, "9f396ad00dff938ecfb98613b2802a7fbfa6e76024e931df3e50df872e8a263c")
BC_INPUT = b"123456789 * 987654321\nquit\n"
BC_OUTPUT = b"121932631112635269\n"
# A different installed application supplies only the system components.
# Its own main never enters the test volume.
SYSTEM = (2268456, "aa96bf1dad7bb89846fd4fa33de199daf1932af6ecc640be016bca9fe2caf02d")
GAWK = (5878126, "a9063d51cb82eb79eb058a014296fa1075a4f0970c2046c191d18090246aa479")
READLINE = (362728, "a668abed1294db92e97c5cde93c48b4e7ebfee4917f6fc011b4043897dd425af")
TINFO = (220464, "882ca9e666110885deb895c1cd3e52d1cc51b34d411197a2acfa1b64272fce12")
LOADER = (225576, "44ef4855974518de0d724cbb73363d110cae78f959f8167f60d9379aebbac30a")
LIBC = (1995216, "f46620555bc36dbc5dbbfc838379a935ddb16bddd8bfb90bb1417ead67651631")
OUTPUT = b"Hello, world!\n"
MODES = ("normal", "bad-loader", "bad-libc")
CATALOG_MODES = MODES + ("bad-readline", "bad-dependent")
MODULES = (
    ("ld-orbita", "ld-orbita.orbimg", b"ld-linux-x86-64.so.2", LOADER, "bad-loader"),
    ("libc", "libc.so.6.orbimg", b"libc.so.6", LIBC, "bad-libc"),
    ("readline", "libreadline.so.8.orbimg", b"libreadline.so.8", READLINE, "bad-readline"),
    ("tinfo", "libtinfo.so.6.orbimg", b"libtinfo.so.6", TINFO, "bad-dependent"),
)


class Case(NamedTuple):
    name: str
    executable: tuple
    headers: int
    extra: int
    reader_calls: int
    output: bytes
    modules: tuple


def breakpoint_case(path):
    return local_probe(path, "breakpoint")


def local_probe(path, name):
    """Build only our local PIE. Record its bytes before the home-volume copy."""
    if name not in ("breakpoint", "signal-queue"):
        raise ValueError("unknown signal probe")
    if path.exists() or path.is_symlink():
        raise FileExistsError(path)
    subprocess.run(["gcc", "-std=gnu17", "-O2", "-fPIE", "-pie", "-Wl,-z,noexecstack",
                    "-Wall", "-Wextra", "-Werror", "-o", path,
                    HERE / "fixtures/source-command" / f"{name}.c"], check=True, timeout=45)
    data = path.read_bytes()
    # The pinned reader checks the program headers and actual dependencies.
    # Count its single-libc preads independently for this compiler's output.
    count, = struct.unpack_from("<H", data, 56)
    headers = 64 + 56 * count
    rows = list(struct.iter_unpack("<II6Q", data[64:headers]))
    dynamic, = [row for row in rows if row[0] == 2]
    size = dynamic[5]
    table = list(struct.iter_unpack("<QQ", data[dynamic[2]:dynamic[2] + size]))
    versions, = [value for tag, value in table if tag == 0x6ffffffe]
    length, = [row[5] for row in rows if row[0] == 1 and row[1] == 4 and row[2] == row[3] == 0]
    if (sum(tag == 1 for tag, _ in table) != 1 or versions + 16 > length
            or [row[1] for row in rows if row[0] == 1] != [4, 5, 4, 6]):
        raise ValueError("expected four segments and a single libc dependency")
    aux, = struct.unpack_from("<H", data, versions + 2)
    if not 1 <= aux <= 64 or versions + 16 + 16 * aux > length:
        raise ValueError("invalid version table")
    extra = size + 28 + 10 + 16 + 16 * aux
    output = b"SIGTRAP SI_KERNEL on altstack, registers restored, three child signals verified\n"
    if name == "signal-queue":
        output = b"Queued signals: coalescing, real-time FIFO and handler verified\n"
    return Case(name, (len(data), sha256(data).hexdigest()), headers, extra, 9, output, MODULES[:2])


def select(mode, dd, bc, probe=None):
    if probe is not None:
        if dd or bc or mode != "normal" or probe.name not in ("breakpoint", "signal-queue"):
            raise ValueError("signal probe requires its own normal launch")
        return probe
    if (dd and bc) or mode not in (CATALOG_MODES if bc else MODES):
        raise ValueError("invalid command or refusal profile")
    if bc:
        return Case("bc", BC, 792, 868, 7, BC_OUTPUT, MODULES)
    if dd:
        return Case("dd", DD, 848, 710, 9, b"", MODULES[:2])
    return Case("hello", PROGRAM, 848, 646, 9, OUTPUT, MODULES[:2])


def checked(data, pin):
    if (len(data), sha256(data).hexdigest()) != pin:
        raise ValueError("wrong pinned command or system component")
    return data


def input_file(path, pin):
    if not path.is_file() or path.is_symlink():
        raise ValueError("expected a regular local fixture")
    with path.open("rb") as stream:
        return checked(stream.read(pin[0] + 1), pin)


def fixture(root, program, system, mode, *, dd=False, bc=False, probe=None):
    """Only copy the original command. A separate package supplies system files."""
    case = select(mode, dd, bc, probe)
    original = input_file(program, case.executable)
    donor = GAWK if bc else SYSTEM
    raw = input_file(system, donor)
    names = ((b"gawk", b"ld-linux-x86-64.so.2", b"libc.so.6", b"libgmp.so.10",
              b"libm.so.6", b"libmpfr.so.6", b"libreadline.so.8", b"libsigsegv.so.2", b"libtinfo.so.6")
             if bc else (b"cat", b"ld-linux-x86-64.so.2", b"libc.so.6"))
    if raw[:16] != struct.pack("<8sII", b"ORBIMG\x05\x01", donor[0], len(names)):
        raise ValueError("unexpected system component source")
    cursor = 16
    members = {}
    for name in names:
        n, size = struct.unpack_from("<II", raw, cursor)
        cursor += 8
        if raw[cursor:cursor + n] != name:
            raise ValueError("unexpected native component")
        cursor += n
        members[name] = memoryview(raw)[cursor:cursor + size]
        cursor += size
    if cursor != len(raw):
        raise ValueError("trailing system bytes")
    files = {"old": original}
    for target, _, key, pin, corrupt in case.modules:
        data = checked(bytes(members[key]), pin)
        if mode == corrupt:
            data = data[:-1] + bytes([data[-1] ^ 1])
        files[target] = data
    for name, data in files.items():
        with (root / name).open("xb") as f:
            f.write(data)
    if dd or bc:
        with (root / "sample").open("xb") as f:
            f.write(BC_INPUT if bc else DATA)
    return tuple(files.values())


def metrics(serial, *, embedded, reader_profile, mode, dd=False, bc=False, batched=False, probe=None):
    """Validate the actual single-use reader, command and clock domains."""
    case = select(mode, dd, bc, probe)
    if reader_profile not in DRIVER["PROFILES"] or batched and mode != "normal":
        raise ValueError("unexpected linked test profile")
    if any(s in serial for s in ("PANIC:", "Exception Type", "compat offloaded", "desktop: load elf")):
        raise ValueError("unexpected launch or failure")
    records = [s for s in serial.splitlines() if s.startswith(("native:", "source-", "linux: command"))]

    def take(pattern):
        match = re.fullmatch(pattern, records.pop(0)) if records else None
        if not match:
            raise ValueError("missing, reordered or inconsistent linked marker")
        return tuple(map(int, match.groups()))

    reader, = take(rf"native: Linux ring3 pid=([1-9]\d*) calls={case.reader_calls} exit=0 "
                   r"load_ms=\d+ run_ms=\d+ peak_threads=1 unknown=0")
    reader_prepare, reader_enter = take(
        f"native: console entry pid={reader} reader=true " + r"prepare_us=(\d+) entering_us=([1-9]\d*)")
    program, extra, stdout = case.executable, case.extra, case.output
    lengths = [pin[0] for _, _, _, pin, _ in case.modules]
    system_bytes = sum(lengths)
    result = dict(mode=mode, command=case.name, program_sha256=program[1], reader_calls=case.reader_calls,
                  program_bytes=program[0], reader_profile=reader_profile,
                  header_bytes=case.headers, metadata_bytes=extra, reader_input_bytes=case.headers + extra,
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
            f"source-linked: pid={pid} system_bytes={system_bytes} "
            + r"opened_us=([1-9]\d*) verified_us=([1-9]\d*) mapped_us=([1-9]\d*)")
        if batched:
            # Consecutive chains, 504 bytes of payload per sector. Complete
            # nonfinal 512-sector batches are hashed during the next read.
            counts = [(n + 503) // 504 for n in lengths]
            requests = sum((n + 511) // 512 for n in counts)
            callbacks = (requests - len(counts)) * 512 * 504
            take(f"source-disk: pid={pid} requests={requests} sectors={sum(counts)} callback_bytes={callbacks}")
            result.update(system_requests=requests, system_sectors=sum(counts), callback_bytes=callbacks)
        if pid == reader or prepare_ms != prepare // 1000 or not opened < verified <= mapped <= finished:
            raise ValueError("invalid command, system read or elapsed time")
        result.update(command_calls=calls, command_prepare_us=prepare, command_run_ms=run_ms,
                      system_bytes=system_bytes, system_read_verify_us=verified - opened,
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
        f"native: source reader_pid={reader} bytes={program[0]} header_bytes={case.headers} regions=4 "
        + r"begin_us=([1-9]\d*) access_us=(\d+) reader_open_us=(\d+) reader_run_us=(\d+) "
        + r"check_us=(\d+) ready_us=([1-9]\d*)")
    take(f"source-extra: pid={reader} bytes={extra}")
    initial, free = take(f"source-stack: pid={reader} committed_bytes=8192 "
                         + r"initial_bytes=([1-9]\d*) free_bytes=([1-9]\d*)")
    if reader_profile in ("high", "both"):
        take(f"source-code: pid={reader} sparse_rx_bytes=4096")
    if embedded:
        take(f"source-reader: pid={reader} embedded_bytes=3371")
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


def exercise(qmp, out, root, verifier, *, files, embedded, reader_profile, mode, dd=False, bc=False,
             batched=False, probe=None):
    case = select(mode, dd, bc, probe)
    command, capture, persisted, serial, before = DRIVER["authorize"](
        qmp, out, root, verifier, check_renamed=False)
    # dd itself opens the source and destination, with no shell redirection.
    if dd:
        command("./old if=sample of=clone status=none")
    else:
        command("./old -q sample > answer" if bc else "./old > answer")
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
        persisted("answer", case.output)
    if bc:
        persisted("sample", BC_INPUT)
    persisted("old", files[0])
    for (_, name, _, _, _), expected in zip(case.modules, files[1:], strict=True):
        actual = subprocess.check_output(
            [verifier, "read", root / "disk.img", "/system/lib/x86-64/" + name], timeout=15)
        if actual != expected:
            raise ValueError("system file changed")
    command("cat answer" if mode == "normal" and not dd else "cat status")
    capture(("linked-" if case.name == "hello" else f"linked-{case.name}-") + mode)
    serial_text = serial.read_text(errors="replace")
    if not serial_text.startswith(before) or serial_text.count("UEFI entry reached") != 1:
        raise ValueError("linked operation spans two boots")
    result = metrics(serial_text[len(before):], embedded=embedded, reader_profile=reader_profile,
                     mode=mode, dd=dd, bc=bc, batched=batched, probe=probe)
    if dd and mode == "normal":
        result.update(copied_bytes=len(DATA), copy_sha256=sha256(DATA).hexdigest())
    if bc:
        result.update(sample_sha256=sha256(BC_INPUT).hexdigest(), sample_bytes=len(BC_INPUT))
    result.update(shell_status=int(status), system_sha256=[sha256(v).hexdigest() for v in files[1:]])
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ORBITA_SOURCE_LINKED_PASS", json.dumps(result), flush=True)


if __name__ == "__main__":
    from gui_fixture import arguments, run
    parser = arguments(__doc__)
    parser.add_argument("--program", type=Path, help="pinned raw x86-64 GNU Hello, dd or bc")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--dd", action="store_true", help="use dd to create and write a new guest file")
    group.add_argument("--bc", action="store_true", help="require a script and an indirect catalog dependency")
    group.add_argument("--breakpoint", action="store_true",
                       help="build the local PIE for a desktop-breakpoint kernel, omit --program")
    group.add_argument("--signal-queue", action="store_true",
                       help="build an x86-64 rt_tgsigqueueinfo probe, omit --program")
    parser.add_argument("--system", type=Path, required=True, help="native gawk.orbimg for bc, otherwise cat.orbimg")
    parser.add_argument("--mode", choices=CATALOG_MODES, default="normal")
    parser.add_argument("--embedded", action="store_true", help="require built-in user reader and mode-only fixture")
    parser.add_argument("--batched", action="store_true", help="require the test-source-disk AHCI counters")
    DRIVER["reader_arguments"](parser)
    args = parser.parse_args()
    local = args.breakpoint or args.signal_queue
    if local != (args.program is None):
        parser.error("provide a program or a single local signal probe")
    if local and args.mode != "normal":
        parser.error("local probes require the normal system components")
    if args.batched and args.mode != "normal":
        parser.error("--batched requires a complete system read")
    if args.mode not in MODES and not args.bc:
        parser.error("readline and indirect dependency tests require --bc")
    DRIVER["inspect"](args.pkg, embedded=args.embedded)
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp).resolve()
        program = directory / "probe" if local else args.program
        probe = local_probe(program, "signal-queue" if args.signal_queue else "breakpoint") if local else None
        files = fixture(directory, program, args.system, args.mode, dd=args.dd, bc=args.bc, probe=probe)
        seed = "seed-source-linked" + ("-bc" if args.bc else "-dd" if args.dd else "")
        run(args, lambda *a: exercise(*a, files=files, mode=args.mode, embedded=args.embedded,
                                      reader_profile=args.reader_profile, dd=args.dd, bc=args.bc,
                                      batched=args.batched, probe=probe),
            cpus=1, seed=seed + "=" + str(directory))
