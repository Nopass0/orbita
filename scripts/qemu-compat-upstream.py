#!/usr/bin/env python3
"""Check an original Debian or W64DevKit binary inside an offline Orbita VM.

The utility must be supplied separately, and is treated as inert data on
the host. Check the execution path in addition to the program's output.
Approved x86-64 commands must execute directly on the CPU in Orbita ring 3.
"""
import gzip
import json
import re
from hashlib import sha256
from io import BytesIO
from pathlib import Path
import subprocess
import tarfile
from tempfile import TemporaryDirectory

from gui_fixture import actions, arguments, gui, run

DEB = "6d4d6b154f3147771709e47ac2fca84c38d9bd57407cf0bc1f806f9fc082b9fc"
ELF = "d11869f8c475e8161ce7790b54264c3fc02524c93ed3b20b242e0118bc2c2fbb"
PE = "757e1f716ee4852020df07dd728e0f96e408a40d671d5c1accdc5f3875d47e9a"
TEXT = "Orbita · Linux\n".encode("utf-8")
XXD = "dc9742c877d76aae7bc20f1970de152e0f2132d68624e7931acd49e80b8fdfc2"
XXD_BINARY = b"\0\x07\xff\x80" + "Orbita · Windows 🪐\n".encode("utf-8")
XXD_TEXT = "Orbita · Windows\n".encode("utf-8")
CONFIG = "1abbdda5bf7b31762677e8131721d6bb9474b1b18a26d266a4d1ab0b304d2a01"
PROJECT = (b"Name: OrbitaMath\nDescription: Local project\nVersion: 3.7.2\n"
           b"Libs: -lorbitmath -lm\nCflags: -DORBITA=1\n")
FILT = "9bb8da93ba72bb3d919aba7b41c1a8e78b7e0464cdce2a0d3cc6211781c341e5"
SYMBOLS = b"?add@Math@@YAHHH@Z\n?ping@@YAXXZ\n"
FILT_HELP = (b"usage: vc++filt [-_ahnp] [symbols...] <input\n  -_     32-bit mode\n"
             b"  -a     print access specifiers\n  -h     print usage message\n"
             b"  -n     64-bit mode\n  -p     do not print parameters\n")
NROFF = "fd9eeb1e6b3e4f66c39b52a2626e215dfad7b3fa1ebece6c7c737866e5c29e04"
MANUAL = b".TH DEMO 1\n.PP\norbita manual test\n.br\nsecond line\n"
NROFF_HELP = "af70f8e2d3a36f4ac34257ba704bc17d54472d6cf40e01a1c5b3910f34671050"
NROFF_TITLE = b"\x1b[4mDEMO\x1b[24m(1)"
NROFF_PAGE = (NROFF_TITLE + b" " * 21 + b"General Commands Manual" + b" " * 20 + NROFF_TITLE
              + b"\n\n       orbita manual test\n       second line\n\n" + b" " * 71 + NROFF_TITLE + b"\n")
WINDOWS = {
    "nroff": ("nroff.exe", 184472, NROFF),
    "filt": ("vc++filt.exe", 20624, FILT),
    "w64": ("make2compdb.exe", 44184, PE),
    "xxd": ("xxd.exe", 44688, XXD),
    "config": ("pkg-config.exe", 46232, CONFIG),
    "project": ("pkg-config.exe", 46232, CONFIG),
}
CASES = {
    "nroff": (("usage", "compat run nroff.exe -h", 0),
              ("manual", "compat run --stdin plain.1 nroff.exe -man", 0)),
    "filt": (("names", "compat run --stdin symbols.txt vc++filt.exe -p", 0),
             ("full", "compat run --stdin symbols.txt vc++filt.exe", 0),
             ("usage", "compat run vc++filt.exe -h", 0),
             ("invalid", "compat run vc++filt.exe -z", 1)),
    "gunzip": (("version", "compat run gunzip.orbimg -V", 0),
               ("text", "compat run --stdin sample.gz gunzip.orbimg -c", 0)),
    "w64": (("version", "compat run make2compdb.exe --version", 0),
            ("text", "compat run --stdin build.txt make2compdb.exe", 0)),
    "xxd": (("columns", "compat run --stdin sample.bin xxd.exe -p -u -c 8", 0),
            ("decoded", "compat run --stdin source.hex xxd.exe -r -p", 0),
            ("tail", "compat run --input sample.bin xxd.exe -p -s -5 sample.bin", 0),
            ("middle", "compat run --input sample.bin xxd.exe -p -s 4 -l 6 sample.bin", 0),
            ("denied", "compat run xxd.exe sample.bin", 2)),
    "project": (("version", "compat run --input app.pc pkg-config.exe --modversion app.pc", 0),
                ("flags", "compat run --input app.pc pkg-config.exe --libs --cflags app.pc", 0),
                ("packages", "compat run --input app.pc pkg-config.exe --with-path=C: --list-package-names", 0),
                ("other", "compat run --input app.pc pkg-config.exe --modversion lib.pc", 1)),
    "config": (("version", "compat run pkg-config.exe --modversion pkg-config", 0),
               ("search", "compat run pkg-config.exe --variable=pc_path pkg-config", 0),
               ("missing", "compat run pkg-config.exe --modversion sample", 1)),
}
RESULTS = {
    "nroff": ("nroff", "W64DEVKIT_NROFF_PASS"),
    "filt": ("filt", "W64DEVKIT_FILT_PASS"),
    "gunzip": ("debian", "DEBIAN_GUNZIP_PASS"),
    "w64": ("windows", "W64DEVKIT_MAKE2COMPDB_PASS"),
    "xxd": ("xxd", "W64DEVKIT_XXD_PASS"),
    "config": ("config", "W64DEVKIT_CONFIG_PASS"),
    "project": ("project", "W64DEVKIT_PROJECT_PASS"),
}


def prepare_debian(source, work, compressed):
    if source.is_symlink() or not source.is_file() or source.stat().st_size != 95068:
        raise ValueError("expected an unmodified Debian trixie klibc-utils package")
    archive = source.read_bytes()
    if sha256(archive).hexdigest() != DEB:
        raise ValueError("wrong package checksum")
    local = work / "input.deb"
    local.write_bytes(archive)
    data = subprocess.check_output(["dpkg-deb", "--fsys-tarfile", local], timeout=10)
    with tarfile.open(fileobj=BytesIO(data)) as tar:
        entry = tar.getmember("./usr/lib/klibc/bin/gunzip")
        if not entry.isfile() or entry.size != 36440:
            raise ValueError("expected the regular static utility")
        program = tar.extractfile(entry).read()
    if sha256(program).hexdigest() != ELF:
        raise ValueError("unrecognized gunzip ELF")
    (work / "gunzip").write_bytes(program)
    # Stored and fixed-Huffman samples exercise separate paths in gunzip.
    plain = TEXT * 4 if compressed else TEXT
    stream = gzip.compress(plain, compresslevel=9 if compressed else 0, mtime=0)
    if compressed and (len(stream) >= len(plain) or stream[10] & 6 != 2):
        raise ValueError("expected a smaller, fixed-Huffman DEFLATE stream")
    (work / "sample.gz").write_bytes(stream)
    print(f"gzip sample {len(stream)} B -> {len(plain)} B", flush=True)
    print("Verified Debian klibc-utils 2.0.14-1 amd64", ELF, flush=True)


def prepare_windows(source, work, profile):
    name, size, digest = WINDOWS[profile]
    if source.is_symlink() or not source.is_file() or source.stat().st_size != size:
        raise ValueError(f"expected {name} from W64DevKit x64 2.12.1")
    with source.open("rb") as stream:
        data = stream.read(size + 1)
    if len(data) != size or sha256(data).hexdigest() != digest:
        raise ValueError(f"unrecognized {name}")
    (work / name).write_bytes(data)
    if profile == "nroff":
        (work / "plain.1").write_bytes(MANUAL)
    elif profile == "filt":
        (work / "symbols.txt").write_bytes(SYMBOLS)
    elif profile == "xxd":
        (work / "sample.bin").write_bytes(XXD_BINARY)
        (work / "source.hex").write_bytes(XXD_TEXT.hex().encode("ascii") + b"\n")
    elif profile == "project":
        (work / "app.pc").write_bytes(PROJECT)
        (work / "lib.pc").write_bytes(PROJECT.replace(b"3.7.2", b"9.9.9"))
    elif profile == "w64":
        (work / "build.txt").write_bytes(b"gcc -o main main.c\n")
    print(f"Verified W64DevKit 2.12.1 {name}", digest, flush=True)


def verify(data, label, profile, compressed=False):
    if profile == "nroff":
        if label == "usage":
            return len(data) == 489 and sha256(data).hexdigest() == NROFF_HELP
        return label == "manual" and data == NROFF_PAGE
    if profile == "filt":
        return data == {
            "names": b"Math::add\nping\n",
            "full": b"int __cdecl Math::add(int,int)\nvoid __cdecl ping(void)\n",
            "usage": FILT_HELP,
            "invalid": FILT_HELP,
        }.get(label)
    if profile == "project":
        return data == {
            "version": b"3.7.2\n",
            "flags": b"-DORBITA=1 -lorbitmath -lm\n",
            "packages": b"app\n",
            "other": b"pkg-config: could not find package 'lib.pc'\n",
        }.get(label)
    if profile == "config":
        return data == {
            "version": b"0.35.0\n",
            "search": b"/lib/pkgconfig;/share/pkgconfig\n",
            "missing": b"pkg-config: could not find package 'sample'\n",
        }.get(label)
    if profile == "xxd":
        if label == "columns":
            rows = (XXD_BINARY[i:i+8].hex().upper() for i in range(0, len(XXD_BINARY), 8))
            return data == ("\n".join(rows) + "\n").encode("ascii")
        if label == "decoded":
            return data == XXD_TEXT
        if label in ("tail", "middle"):
            chunk = XXD_BINARY[-5:] if label == "tail" else XXD_BINARY[4:10]
            return data == chunk.hex().encode("ascii") + b"\n"
        return label == "denied" and data == b"xxd: error opening input file: sample.bin\n"
    if profile == "w64":
        if label == "version":
            return data.strip() == b"Version: 2026-09-15"
        try:
            rows = json.loads(data)
        except (ValueError, UnicodeError):
            return False
        if not isinstance(rows, list) or len(rows) != 1 or not isinstance(rows[0], dict):
            return False
        row = rows[0]
        return (row.get("file") == "main.c" and row.get("directory") in ("C:", "C:/", "C:\\")
                and row.get("output") == "main"
                and row.get("arguments") == ["gcc", "-o", "main", "main.c"])
    if profile != "gunzip":
        return False
    if label == "version":
        return b"1.2.4" in data and b"DECOMPRESS_ONLY" in data
    return data == (TEXT * 4 if compressed else TEXT)


def commands(profile, imported):
    if not imported or profile == "gunzip":
        return CASES[profile]
    program = WINDOWS[profile][0]
    target = program.removesuffix(".exe") + ".orbimg"
    return tuple((label, line.replace(program, target, 1), code)
                 for label, line, code in CASES[profile])


def check_native(log, cases, platform="Windows"):
    if "compat offloaded to AP worker" in log:
        raise RuntimeError("unexpected interpreter fallback")
    pattern = (rf"^native: {platform} ring3 pid=(\d+) calls=(\d+) exit=(-?\d+) load_ms=(\d+) "
               r"run_ms=(\d+) peak_threads=1 unknown=0\r?$")
    records = [tuple(map(int, row)) for row in re.findall(pattern, log, re.M)]
    wanted = [code for _, _, code in cases for _ in range(2)]
    if (log.count(f"native: {platform} ring3") != len(wanted)
            or [row[2] for row in records] != wanted
            or len({row[0] for row in records}) != len(wanted)
            or any(not pid or not calls for pid, calls, *_ in records)):
        raise RuntimeError(f"expected a distinct direct CPU launch per command, {records!r}")
    return records


def exercise(qmp, out, root, verifier, *, profile, compressed, imported=False):
    serial = root / "serial.log"
    prefix, result = RESULTS[profile]
    key, _, capture, persisted = actions(qmp, out, root, verifier, prefix)
    gui["wait_ready"](serial, "software", 120)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)

    def command(line):
        def send(*codes, hold):
            special = {"$": ("shift", "4"), "?": ("shift", "slash"), "V": ("shift", "v"),
                       "C": ("shift", "c"), "=": ("equal",), "_": ("shift", "minus")}
            if len(codes) == 1:
                codes = special.get(codes[0], codes)
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](line, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 2)

    errors = []
    cases = commands(profile, imported)
    for label, cmd, expected_code in cases:
        command(cmd + " > " + label)
        try:
            data = persisted(label)
        except TimeoutError:
            capture("failed-" + label)
            errors.append(f"no redirected output for {label}")
            data = b""
        print(f"{label} output {data[:240]!r}", flush=True)
        if not verify(data, label, profile, compressed):
            errors.append(f"unexpected {label} output")
        command(cmd)
        command(f"echo $? > status{label}")
        status = persisted("status" + label)
        print(f"{label} interactive status {status!r}", flush=True)
        wanted = str(expected_code).encode("ascii")
        if status.strip() != wanted:
            errors.append(f"unexpected {label} status, expected {wanted!r}")
        capture(label)
    command("cat " + " ".join(label for label, _, _ in cases))
    capture("output")
    log = serial.read_text(errors="replace")
    try:
        records = check_native(log, cases, "Windows" if profile in WINDOWS else "Linux")
        for pid, calls, status, load, elapsed in records:
            print(f"ring3 pid={pid} calls={calls} exit={status} load_ms={load} run_ms={elapsed}")
    except RuntimeError as error:
        errors.append(str(error))
    if log.count("UEFI entry reached") != 1 or "PANIC:" in log or "Exception Type" in log:
        errors.append("guest boot failed")
    if errors:
        raise RuntimeError("\n".join(errors))
    print(result, flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--deb", type=Path, help="klibc-utils_2.0.14-1_amd64.deb")
    target.add_argument("--exe", type=Path, help="make2compdb.exe from W64DevKit x64 2.12.1")
    target.add_argument("--nroff", type=Path, help="nroff.exe from W64DevKit x64 2.12.1")
    target.add_argument("--filt", type=Path, help="vc++filt.exe from W64DevKit x64 2.12.1")
    target.add_argument("--xxd", type=Path, help="xxd.exe from W64DevKit x64 2.12.1")
    target.add_argument("--pkg-config", type=Path, help="pkg-config.exe from W64DevKit x64 2.12.1")
    target.add_argument("--project", type=Path, help="pkg-config.exe with one explicitly selected .pc file")
    parser.add_argument("--import-files", action="store_true",
                        help="copy only a converted ORBIMG and the input data to the test disk")
    parser.add_argument("--compressed", action="store_true",
                        help="DEFLATE fixed Huffman sample for --deb in addition to version")
    args = parser.parse_args()
    if args.compressed and not args.deb:
        parser.error("--compressed requires --deb")
    with TemporaryDirectory(prefix="orbita-upstream-") as temp:
        work = Path(temp)
        if args.deb:
            prepare_debian(args.deb, work, args.compressed)
            profile = "gunzip"
        else:
            candidates = {"w64": args.exe, "xxd": args.xxd, "config": args.pkg_config,
                          "project": args.project, "filt": args.filt, "nroff": args.nroff}
            profile, source = next((p, path) for p, path in candidates.items() if path)
            prepare_windows(source, work, profile)
        mode = "import" if args.import_files else "seed"
        run(args, lambda *ctx: exercise(*ctx, profile=profile, compressed=args.compressed,
                                        imported=args.import_files),
            cpus=2, seed=f"{mode}-{profile}={work}")
