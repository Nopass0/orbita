"""Bounded mapping reports for two pinned vendor modules. No code is loaded."""
from hashlib import sha256
from pathlib import Path
import subprocess

import desktop_library_report
import source_layout


ADDON = "updater.node"
ADDON_PIN = 5_745_952, "ad9bd123733ba29037018c66c4637afd1fd7bfb5ff094e6ca1f8f9ef76b0fb6b"
ADDON_PAGES = "32b2aa4185731d52c0fa4d039a90e601e6a706a4e310bfe50a4f53488944ef58"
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


def mapping(original, candidate, *, addon=False):
    result = subprocess.run([TOOL.resolve(strict=True), "library"], input=candidate, capture_output=True, timeout=60)
    if result.returncode == 1 and not result.stdout and b"invalid Orbita library" in result.stderr:
        return {"result": "declined"}
    result.check_returncode()
    # Measure against the unmodified, pinned input, including the hash and
    # the complete segment bodies. Never publish the temporary header copy.
    data = desktop_library_report.mappings(original, result.stdout, addon=addon)
    if addon:
        data["entry"] = int.from_bytes(original[24:32], "little")
    return dict(result="mapped", **data)


def addon_location(owner, member):
    """Classify only a sibling of the reviewed owner, without emitting package paths."""
    if (owner.name != "Discord" or member.name != ADDON or not member.is_relative_to(owner.parent)
            or ".." in member.parts or ".." in owner.parts):
        raise ValueError("unexpected addon placement")
    relative = member.relative_to(owner.parent)
    folders = relative.parts[:-1]
    if not folders:
        kind = "sibling"
    elif folders == ("resources",):
        kind = "resources"
    elif folders[:2] == ("resources", "app.asar.unpacked"):
        kind = "unpacked"
    elif folders[0] == "resources":
        kind = "nested_resources"
    else:
        kind = "other"
    return dict(group=kind, depth=len(folders),
                relative_sha256=sha256(relative.as_posix().encode("utf-8")).hexdigest())


def inspect_addon(path, image):
    """Measure the unchanged native extension. Never reinterpret it as a command."""
    if (image["role"] != "library" or image["executable_mode"] is not True
            or (image["bytes"], image["sha256"]) != ADDON_PIN
            or image["page_table_sha256"] != ADDON_PAGES or image["needed"] != sorted(NEEDED)
            or path.stat().st_size != ADDON_PIN[0]):
        raise ValueError("unreviewed native addon")
    source = path.read_bytes()
    if (len(source), sha256(source).hexdigest()) != ADDON_PIN:
        raise ValueError("changed native addon")
    return dict(tls=tls_shape(source), **mapping(source, source, addon=True))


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
