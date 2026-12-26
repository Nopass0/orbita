#!/usr/bin/env python3
"""Check an original Debian or W64DevKit binary inside an offline Orbita VM.

The utility must be supplied separately, and is treated as inert data on
the host. Only the guest's bounded CPU interpreter executes instructions.
"""
import gzip
import json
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
XXD_CASES = (
    ("columns", "compat run --stdin sample.bin xxd.exe -p -u -c 8"),
    ("decoded", "compat run --stdin source.hex xxd.exe -r -p"),
    ("denied", "compat run xxd.exe sample.bin"),
)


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


def prepare_windows(source, work, *, xxd=False):
    name, size, digest = ("xxd.exe", 44688, XXD) if xxd else ("make2compdb.exe", 44184, PE)
    if source.is_symlink() or not source.is_file() or source.stat().st_size != size:
        raise ValueError(f"expected {name} from W64DevKit x64 2.12.1")
    with source.open("rb") as stream:
        data = stream.read(size + 1)
    if len(data) != size or sha256(data).hexdigest() != digest:
        raise ValueError(f"unrecognized {name}")
    (work / name).write_bytes(data)
    if xxd:
        (work / "sample.bin").write_bytes(XXD_BINARY)
        (work / "source.hex").write_bytes(XXD_TEXT.hex().encode("ascii") + b"\n")
    else:
        (work / "build.txt").write_bytes(b"gcc -o main main.c\n")
    print(f"Verified W64DevKit 2.12.1 {name}", digest, flush=True)


def verify(data, label, windows, compressed, *, xxd=False):
    if xxd:
        if label == "columns":
            rows = (XXD_BINARY[i:i+8].hex().upper() for i in range(0, len(XXD_BINARY), 8))
            return data == ("\n".join(rows) + "\n").encode("ascii")
        if label == "decoded":
            return data == XXD_TEXT
        return label == "denied" and data == b"xxd: error opening input file: sample.bin\n"
    if windows:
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
    if label == "version":
        return b"1.2.4" in data and b"DECOMPRESS_ONLY" in data
    return data == (TEXT * 4 if compressed else TEXT)


def exercise(qmp, out, root, verifier, *, windows, compressed, xxd=False):
    serial = root / "serial.log"
    prefix = "xxd" if xxd else "windows" if windows else "debian"
    key, _, capture, persisted = actions(qmp, out, root, verifier, prefix)
    gui["wait_ready"](serial, "software", 120)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)

    def command(line):
        def send(*codes, hold):
            special = {"$": ("shift", "4"), "?": ("shift", "slash"), "V": ("shift", "v")}
            if len(codes) == 1:
                codes = special.get(codes[0], codes)
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](line, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 2)

    errors = []
    cases = [("version", "compat run gunzip -V"),
             ("text", "compat run --stdin sample.gz gunzip -c")]
    if windows:
        cases = [("version", "compat run make2compdb.exe --version"),
                 ("text", "compat run --stdin build.txt make2compdb.exe")]
    if xxd:
        cases = XXD_CASES
    for label, cmd in cases:
        command(cmd + " > " + label)
        try:
            data = persisted(label)
        except TimeoutError:
            capture("failed-" + label)
            errors.append(f"no redirected output for {label}")
            data = b""
        print(f"{label} output {data[:240]!r}", flush=True)
        if not verify(data, label, windows, compressed, xxd=xxd):
            errors.append(f"unexpected {label} output")
        command(cmd)
        command(f"echo $? > status{label}")
        status = persisted("status" + label)
        print(f"{label} interactive status {status!r}", flush=True)
        wanted = b"2" if xxd and label == "denied" else b"0"
        if status.strip() != wanted:
            errors.append(f"unexpected {label} status, expected {wanted!r}")
        capture(label)
    command("cat " + " ".join(label for label, _ in cases))
    capture("output")
    log = serial.read_text(errors="replace")
    if "compat offloaded to AP worker" not in log:
        errors.append("interactive program did not reach AP worker")
    if log.count("UEFI entry reached") != 1 or "PANIC:" in log or "Exception Type" in log:
        errors.append("guest boot failed")
    if errors:
        raise RuntimeError("\n".join(errors))
    result = "W64DEVKIT_MAKE2COMPDB_PASS" if windows else "DEBIAN_GUNZIP_PASS"
    print("W64DEVKIT_XXD_PASS" if xxd else result, flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--deb", type=Path, help="klibc-utils_2.0.14-1_amd64.deb")
    target.add_argument("--exe", type=Path, help="make2compdb.exe from W64DevKit x64 2.12.1")
    target.add_argument("--xxd", type=Path, help="xxd.exe from W64DevKit x64 2.12.1")
    parser.add_argument("--compressed", action="store_true",
                        help="DEFLATE fixed Huffman sample for --deb in addition to version")
    args = parser.parse_args()
    if args.compressed and not args.deb:
        parser.error("--compressed requires --deb")
    with TemporaryDirectory(prefix="orbita-upstream-") as temp:
        work = Path(temp)
        if args.exe or args.xxd:
            prepare_windows(args.exe or args.xxd, work, xxd=bool(args.xxd))
            seed = "seed-xxd" if args.xxd else "seed-w64"
        else:
            prepare_debian(args.deb, work, args.compressed)
            seed = "seed-gunzip"
        run(args, lambda *ctx: exercise(*ctx, windows=bool(args.exe), compressed=args.compressed,
                                        xxd=bool(args.xxd)),
            cpus=2, seed=f"{seed}={work}")
