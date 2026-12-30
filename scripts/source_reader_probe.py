"""Host QA of the pinned Orbita reader. Input bytes are never mapped as code."""
from hashlib import sha256
from pathlib import Path
import runpy
import struct
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
MAX_COMPACT = 1 << 20
MAX_DESKTOP = 320 << 20
REPLY = struct.Struct("<8s4I")


def _reply(status, used, data, expected_count, spans, *, origin=False):
    """Check the framing, without publishing any addresses or application bytes."""
    if status == 126 and not data:
        return {"result": "declined", "sequential_bytes": used}
    if status != 0 or len(data) < REPLY.size:
        raise ValueError("unexpected reader outcome")
    magic, _, count, records, profile = REPLY.unpack_from(data)
    if origin != (profile == 7):
        raise ValueError("wrong reader profile for private imports")
    extra = 8 if profile in (5, 6, 7) else 0
    if (magic != b"ORBRNG\x01\x01" or count != expected_count or not 1 <= count <= 64
            or used != 64 + count * 56 or not 1 <= records <= min(48, count)
            or records != len(spans) or len(data) != REPLY.size + 20 * records + extra):
        raise ValueError("inconsistent reader header")
    for i, span in enumerate(spans):
        row = struct.unpack_from("<5I", data, REPLY.size + 20 * i)
        expected = tuple(span[key] for key in ("relative", "offset", "stored", "memory", "flags"))
        if row != expected:
            raise ValueError("reader ranges disagree with inspected PIE")
    result = {"result": "ranges", "sequential_bytes": used, "records": records}
    if extra:
        mask = struct.unpack_from("<Q", data, len(data)-8)[0]
        flags = [span["flags"] for span in spans]
        if profile == 7:
            if flags != [4, 5, 6, 6] or mask != 0x7fffffc76f:
                raise ValueError("invalid private dependency catalog")
        elif profile == 6:
            if flags != [4, 5, 6, 6, 6] or mask != (1 << 29) | 15:
                raise ValueError("invalid five-span tool")
        elif flags != [4, 5, 6, 6] or not mask & 1 or mask >> 37:
            raise ValueError("invalid four-span catalog")
        result["direct_imports"] = mask.bit_count()
    return result


def probe(path, report, *, origin=False):
    """Run our freestanding reader as a static Linux tool, outside the guest.

    Only the repository's digest-checked .text can run. The caller passes a
    private regular file opened on stdin. No loader, shlib, command line
    argument or executable path is ever selected by the inspected package.
    """
    length = report["bytes"]
    if not report["pie"] or not 64 <= length <= MAX_DESKTOP:
        return {"result": "outside"}
    desktop = length > MAX_COMPACT
    if origin and not desktop:
        return {"result": "outside"}
    profile = "origin" if origin else "desktop" if desktop else "compact"
    tools = runpy.run_path(str(HERE / "build-source-plan.py"))
    with tempfile.TemporaryDirectory(prefix="orbita-reader-") as temp:
        root = Path(temp)
        pinned = tools["reader"](root, desktop=desktop, origin=origin)
        code = pinned[48:]
        tool = root / "reader"
        subprocess.run(["ld", "-m", "elf_x86_64", "-static", "-nostdlib", "-z", "noexecstack",
                        "-z", "max-page-size=4096", "--build-id=none", "-Ttext", "0x400000",
                        "-o", tool, root / "reader.o"], timeout=15, check=True)
        if tool.read_bytes()[4096:4096 + len(code)] != code:
            raise ValueError("host reader text differs from the pinned image")
        with path.open("rb") as stream:
            if path.stat().st_size != length:
                raise ValueError("file changed during probe")
            result = subprocess.run([tool], stdin=stream, cwd=root, env={},
                                    capture_output=True, timeout=5)
            if result.stderr:
                raise ValueError("unexpected output from reader")
            checked = _reply(result.returncode, stream.tell(), result.stdout,
                             report["header_count"], report["spans"], origin=origin)
            if checked["result"] == "declined":
                from source_reader_refusal import refusal
                checked["refusal_line"] = refusal(root, profile, stream, checked["sequential_bytes"])
        return dict(checked, profile=profile, reader_sha256=sha256(pinned).hexdigest())
