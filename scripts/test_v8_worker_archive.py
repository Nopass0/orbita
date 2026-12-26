"""Run without a compiler, network, downloaded binaries or external utilities."""
import gzip
import io
from pathlib import Path
import runpy
import tarfile
import unittest
import zlib

BASE = Path(__file__).resolve().parents[1]
MEMBERS = (BASE / "apps/elf/src/runtime/v8/server.paths").read_text().splitlines()
read_worker = runpy.run_path(str(BASE / "scripts/check-v8-worker.py"))["read_worker"]


def fixture(names=MEMBERS, *, link=False, image_type=3):
    data = io.BytesIO()
    payload = bytearray(64)
    payload[:7] = b"\x7fELF\x02\x01\x01"
    payload[16:20] = bytes((image_type, 0, 62, 0))
    with tarfile.open(fileobj=data, mode="w", format=tarfile.USTAR_FORMAT) as archive:
        for name in names:
            entry = tarfile.TarInfo(name)
            if link and name == "home/v8":
                entry.type = tarfile.SYMTYPE
                entry.linkname = "other"
            else:
                entry.size = len(payload)
            archive.addfile(entry, io.BytesIO(payload))
    return gzip.compress(data.getvalue(), mtime=0)


class WorkerArchive(unittest.TestCase):
    def reject(self, data):
        with self.assertRaises((ValueError, zlib.error)):
            read_worker(io.BytesIO(data), MEMBERS)

    def test_closed_program_and_library_set(self):
        read_worker(io.BytesIO(fixture()), MEMBERS)
        self.reject(fixture(MEMBERS[:-1]))
        self.reject(fixture(MEMBERS[::-1]))
        for name in ("../home/v8", "home/v80", "debug.trace", "test.args"):
            self.reject(fixture([name] + MEMBERS[1:]))
            self.reject(fixture(MEMBERS + [name]))
        self.reject(fixture(link=True))
        self.reject(fixture(image_type=2))

    def test_corruption_padding_and_second_stream(self):
        packed = fixture()
        for invalid in (b"", packed[:-1], packed + b"\0", packed + packed):
            self.reject(invalid)
        tar = gzip.decompress(packed)
        for offset in [101, 512 + 64, len(tar) - 1]:
            corrupt = bytearray(tar)
            corrupt[offset] ^= 1
            self.reject(gzip.compress(corrupt, mtime=0))


if __name__ == "__main__":
    unittest.main()
