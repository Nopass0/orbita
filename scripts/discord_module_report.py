"""Bounded mapping report for one exact vendor library. No code is loaded."""
from hashlib import sha256
from pathlib import Path
import subprocess

import desktop_library_report
import source_layout


NAME = "libffmpeg.so"
PIN = 2_219_880, "9cb646df7e0bb1a1b7cf20e9acf55bfd273c95dd2ed71222ffd0f7d5fb3e3b1c"
NEEDED = {"libc.so.6", "libdl.so.2", "libgcc_s.so.1", "libm.so.6", "libpthread.so.0"}
TOOL = Path(__file__).resolve().parents[1] / "target/release/examples/source_module"


def template(source):
    layout = source_layout.PROGRAM
    count = int.from_bytes(source[56:58], "little")
    if (not 1 <= count <= 24 or int.from_bytes(source[32:40], "little") != 64
            or int.from_bytes(source[54:56], "little") != layout.size or 64 + count * layout.size > len(source)):
        raise ValueError("unexpected private header table")
    rows = list(layout.iter_unpack(source[64:64 + count * layout.size]))
    writable = next((row for row in rows if row[:2] == (1, 6)), None)
    tls = [row for row in rows if row[0] == 7]
    if not writable or len(tls) != 1:
        raise ValueError("missing or duplicate private template")
    return rows, writable, tls[0]


def tls_shape(source):
    """Measure the empty TLS template against the first writable mapping."""
    _, writable, tls = template(source)
    _, flags, offset, address, _, stored, memory, alignment = tls
    return dict(flags=flags, stored=stored, memory=memory, alignment=alignment,
                file_gap=writable[2] - offset, address_gap=writable[3] - address,
                alignment_residue=address % alignment if alignment else None)


def empty_template(source):
    """Model only a zero-sized initializer at the end of the RX load.

    TLS blocks are allocated separately. There is no byte to read at the
    template address. Keep the original offset, extent, alignment and first
    byte residue. Use the start of the next load as the ORBIMG anchor.
    Only the two addresses in a temporary header copy may change.
    """
    rows, writable, tls = template(source)
    _, _, offset, address, physical, stored, memory, alignment = tls
    previous = [row for row in rows if row[:2] == (1, 5)]
    if ((tls[1], stored, memory, alignment) != (4, 0, 16, 8) or physical != address
            or address % alignment or len(previous) != 1 or writable[2] != offset
            or writable[3] != address + 4096 or writable[4] != writable[3] or writable[6] < memory
            or previous[0][2] + previous[0][5] != offset or previous[0][3] + previous[0][6] != address):
        return None
    at = 64 + rows.index(tls) * source_layout.PROGRAM.size + 16
    return source[:at] + writable[3].to_bytes(8, "little") * 2 + source[at+16:]


def mapping(original, candidate):
    result = subprocess.run([TOOL.resolve(strict=True), "library"], input=candidate, capture_output=True, timeout=60)
    if result.returncode == 1 and not result.stdout and b"invalid Orbita library" in result.stderr:
        return {"result": "declined"}
    result.check_returncode()
    # Measure against the unmodified, pinned input, including the hash and
    # the complete segment bodies. Never publish the temporary header copy.
    return dict(result="mapped", **desktop_library_report.mappings(original, result.stdout))


def inspect(path, image):
    """A host mapping receipt never grants access to a library in the kernel."""
    if (image["role"] != "library" or image["executable_mode"]
            or (image["bytes"], image["sha256"]) != PIN
            or image["needed"] != sorted(NEEDED) or path.stat().st_size != PIN[0]):
        raise ValueError("unreviewed vendor library")
    source = path.read_bytes()
    if (len(source), sha256(source).hexdigest()) != PIN:
        raise ValueError("changed vendor library")
    report = dict(tls=tls_shape(source), **mapping(source, source))
    if report["result"] == "declined":
        candidate = empty_template(source)
        if candidate is not None:
            report["empty_tls"] = mapping(source, candidate)
    return report
