#!/usr/bin/env python3
"""Check ordinary replacement, open file lifetime and mirror persistence.

Build the dedicated FAT disk with scripts/fixtures/desktop-replace/build.py.
Use a test-kit EFI and gui_workflow_disk. The guest reads a fresh shell key
from the active home, never from argv. The optional --reboot also checks
that a fresh desktop can read the published bytes after a cold boot.
Use --unlinked when open files may lose their last name. Omit this flag
to exercise the older conservative EBUSY policy on earlier kernels.
"""
import hashlib
import json
import re
import secrets
import struct
import subprocess
import time

from gui_fixture import actions, arguments, gui, run
from orbita_disk import create

PROGRAM = "orb-save.orbimg"
PHASES = (
    ("make", b"Created document and two drafts\n"),
    ("edit", b"Replaced closed file and saved through open fd\n"),
    ("busy", b"EBUSY on rename and unlink, retry saved after close\n"),
)
UNLINKED = PHASES[:2] + (
    ("live", b"Replaced live file, nlink=0, reopened old fd and kept fresh bytes\n"),
)
ROW = re.compile(
    r"^native: ORBIMG command pid=(\d+) bytes=(\d+) sdk=0 network=offline exit=(-?\d+) "
    r"calls=(\d+) timers=(\d+) enosys=(\d+) stdout=(\d+) stderr=(\d+) elapsed_ms=(\d+)\r?$", re.M)
FIELDS = ("pid", "bytes", "exit", "calls", "timers", "enosys", "stdout", "stderr", "elapsed_ms")
BAD = gui["GUEST_FAILURES"] + ("unowned frame", "kernel fault", "desktop: load elf ",
                              "[app] elf:", "/pkg/elf.orbpkg", "native: ORBIMG console ")


def inspect(disk):
    if disk.stat().st_size != 8 << 20:
        raise ValueError("expected the dedicated save.img disk")
    names = subprocess.check_output(["mdir", "-b", "-i", disk, "::/pkg/"],
                                    text=True, timeout=10).splitlines()
    if names != [f"::/pkg/{PROGRAM}"]:
        raise ValueError(f"unexpected packages {names!r}")
    data = subprocess.check_output(["mcopy", "-i", disk, f"::/pkg/{PROGRAM}", "-"], timeout=20)
    if data[:8] != b"ORBIMG\x05\x01" or int.from_bytes(data[8:12], "little") != len(data):
        raise ValueError("expected one complete ORBIMG v5 command")
    return len(data), hashlib.sha256(data).hexdigest()


def check(log, size, count, phases=PHASES):
    rows = [dict(zip(FIELDS, map(int, m.groups()))) for m in ROW.finditer(log)]
    if (count not in range(1, len(phases) + 1) or len(rows) != count
            or log.count("UEFI entry reached") != 1 or any(token in log for token in BAD)
            or log.count("native: ORBIMG command ") != count
            or len({row["pid"] for row in rows}) != count):
        raise ValueError(f"unexpected boot or native command records {rows!r}")
    for row, (name, report) in zip(rows, phases):
        if (not row["pid"] or row["bytes"] != size or row["exit"] or row["calls"] < 20
                or row["stdout"] != len(report) or row["stderr"] or row["enosys"]):
            raise ValueError(f"failed phase {name} {row!r}")
        row["phase"] = name
    return rows


def expected(key, phase):
    if not re.fullmatch(b"[0-9a-f]{16}", key):
        raise ValueError("missing fresh key")
    states = {
        "make": dict(snote=b"prior:", sdraft=b"draft:", sretry=b"retry:"),
        "edit": dict(snote=b"saved:", sfirst=b"saved:", sretry=b"retry:"),
        "busy": dict(snote=b"final:", scopy=b"final:", sfirst=b"saved:"),
        "live": dict(snote=b"final:", scopy=b"final:", sfirst=b"saved:", sround=b"fresh:"),
    }
    return dict(savekey=key, **{name: prefix + key + b"\n"
                               for name, prefix in states[phase].items()})


def directory(disk, wanted):
    """Verify distinct inode slots and first blocks as well as all retired names.

    The verifier's read command alone cannot distinguish absence from a bad
    chain. Inspect only the small directory table of this disposable image.
    """
    with disk.open("rb") as stream:
        header = stream.read(512)
        magic, version, blocks, count, _, table, data, checksum = struct.unpack_from("<8s7I", header)
        if (magic != b"ORBFS1\0\0" or version != 1 or not 1 <= count <= 4096
                or sum(header[:32]) != checksum or blocks * 512 != disk.stat().st_size
                or not 0 < table < data < blocks or table * 512 + count * 128 > data * 512):
            raise ValueError("invalid disposable OrbitaFS header")
        stream.seek(table * 512)
        raw = stream.read(count * 128)
    entries = {}
    for slot in range(count):
        valid, size, first, name, kind, parent = struct.unpack_from("<III56sII", raw, slot * 128)
        if valid:
            entry = parent, name.split(b"\0", 1)[0]
            if entry in entries:
                raise ValueError("duplicate directory name")
            entries[entry] = slot, size, first, kind
    home = 0
    for name in (b"home", b"user"):
        home, _, _, kind = entries[(home, name)]
        if kind != 1:
            raise ValueError("invalid home directory")
    files = {name.decode("ascii"): meta for (parent, name), meta in entries.items()
             if parent == home and name in (b"snote", b"sdraft", b"sretry", b"sfirst", b"scopy", b"savekey", b"sround")}
    if files.keys() != wanted.keys() or len({m[2] for m in files.values()}) != len(files):
        raise ValueError(f"stale names, missing names or shared data blocks {files!r}")
    for name, (_, n, first, kind) in files.items():
        if n != len(wanted[name]) or kind != 0 or not data <= first < blocks:
            raise ValueError(f"unexpected disk entry {name}")
    return {name: dict(slot=m[0], block=m[2], size=m[1]) for name, m in files.items()}


def exercise(qmp, out, root, verifier, *, size, digest, phases=PHASES, reboot=False):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "save")

    def send(*codes, hold):
        if codes == (";",):
            codes = ("semicolon",)
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    def command(text):
        print(f"Running {text}", flush=True)
        gui["type_console_text"](text, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1, timeout=100)

    def verify(phase, seed):
        wanted = expected(seed, phase)
        for name, content in wanted.items():
            data = persisted(name, content)
            tag = "reboot" if reboot else phase
            (out / f"{tag}-{name}.txt").write_bytes(data)
        # A successful destination can be visible one frame before deletion.
        until = time.monotonic() + 35
        while True:
            try:
                return directory(root / "disk.img", wanted)
            except (KeyError, ValueError):
                if time.monotonic() >= until:
                    raise
                time.sleep(.2)

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    if reboot:
        seed = (out / "make-savekey.txt").read_bytes()
        command("cat snote > sreopen; cat sreopen")
        persisted("sreopen", expected(seed, phases[-1][0])["snote"])
        files = verify(phases[-1][0], seed)
        capture("reboot")
        log = serial.read_text(errors="replace")
        if log.count("UEFI entry reached") != 1 or any(token in log for token in BAD):
            raise ValueError("unclean second boot")
        (out / "reboot.json").write_text(json.dumps(files, indent=2) + "\n")
        print("ORBITA_SAVE_REBOOT_PASS", flush=True)
        return
    seed = secrets.token_hex(8).encode("ascii")
    command(f"echo {seed.decode('ascii')} > savekey")
    persisted("savekey", seed)
    stages = []
    for i, (phase, report) in enumerate(phases, 1):
        dest = f"proof{i}"
        line = f"/pkg/{PROGRAM} {phase} > {dest}; cat {dest}"
        if phase == "edit":
            line += "; cat snote > sfirst"
        elif phase in ("busy", "live"):
            line += "; cat snote > scopy; cat scopy"
        command(line)
        capture(phase)
        rows = check(serial.read_text(errors="replace"), size, i, phases)
        (out / f"{phase}-report.txt").write_bytes(persisted(dest, report))
        stages.append(dict(rows[-1], files=verify(phase, seed)))
        (out / "results.json").write_text(json.dumps(
            dict(image_sha256=digest, stages=stages), indent=2) + "\n")
    print("ORBITA_SAVE_PASS", stages[-1], flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--reboot", action="store_true", help="verify the same disk in a second boot")
    parser.add_argument("--unlinked", action="store_true",
                        help="exercise rename over an open file and nlink=0 after unlink")
    args = parser.parse_args()
    phases = UNLINKED if args.unlinked else PHASES
    size, digest = inspect(args.pkg)
    run(args, lambda *ctx: exercise(*ctx, size=size, digest=digest, phases=phases),
        seed=lambda disk: create(disk, 8), cpus=1, memory_mib=1536,
        reboot=(lambda *ctx: exercise(*ctx, size=size, digest=digest, phases=phases, reboot=True))
        if args.reboot else None)
