"""Test a bounded byte copy into a disposable ESP fixture, never a device.

The fixture uses fixed 128 MiB GPT geometry. The test does not create a
bootable filesystem or install Orbita, and accepts no disk path as input.
"""
from dataclasses import dataclass
from hashlib import sha256
import os
import stat
import struct
from uuid import UUID
from zlib import crc32
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

SECTOR = 512
IMAGE_SIZE = 128 * 1024 * 1024
ESP_FIRST = 2048
ESP_LAST = 133119  # inclusive
START = ESP_FIRST * SECTOR
END = (ESP_LAST + 1) * SECTOR
BLOCK = 1024 * 1024
TOTAL_LBAS = IMAGE_SIZE // SECTOR
LAST_USABLE = TOTAL_LBAS - 34
ENTRY_COUNT = 128
ENTRY_SIZE = 128
ESP_TYPE = UUID("c12a7328-f81f-11d2-ba4b-00a0c93ec93b")
DATA_TYPE = UUID("ebd0a0a2-b9e5-4433-87c0-68b6b72699c7")
DISK_ID = UUID("7b3da1b3-3ada-4043-adc6-1bd0197c1fd3")


def write_fixture_gpt(image):
    """Create the fixed layout in a newly created, empty scratch file."""
    if image.seek(0, 2) != 0:
        raise ValueError("GPT fixture must be empty")
    image.truncate(IMAGE_SIZE)
    mbr = bytearray(SECTOR)
    struct.pack_into("<B3sB3sII", mbr, 446, 0, b"\x00\x02\x00", 0xEE,
                     b"\xff\xff\xff", 1, TOTAL_LBAS - 1)
    mbr[510:] = b"\x55\xaa"
    image.seek(0)
    image.write(mbr)

    entries = bytearray(ENTRY_COUNT * ENTRY_SIZE)
    for i, (kind, first, last, name) in enumerate([
        (ESP_TYPE, ESP_FIRST, ESP_LAST, "Orbita fixture ESP"),
        (DATA_TYPE, ESP_LAST + 1, LAST_USABLE, "Orbita fixture data"),
    ]):
        offset = i * ENTRY_SIZE
        struct.pack_into("<16s16sQQQ", entries, offset, kind.bytes_le,
                         UUID(int=1 + i).bytes_le, first, last, 0)
        label = name.encode("utf-16le")
        entries[offset + 56:offset + 56 + len(label)] = label

    entries_crc = crc32(entries)
    for lba, alternate, entries_lba in [(1, TOTAL_LBAS - 1, 2),
                                       (TOTAL_LBAS - 1, 1, TOTAL_LBAS - 33)]:
        header = bytearray(SECTOR)
        struct.pack_into("<8sIIIIQQQQ16sQIII", header, 0, b"EFI PART",
                         0x00010000, 92, 0, 0, lba, alternate, 34,
                         LAST_USABLE, DISK_ID.bytes_le, entries_lba,
                         ENTRY_COUNT, ENTRY_SIZE, entries_crc)
        struct.pack_into("<I", header, 16, crc32(header[:92]))
        image.seek(entries_lba * SECTOR)
        image.write(entries)
        image.seek(lba * SECTOR)
        image.write(header)
    image.flush()


def read_fixture_tables(path):
    """Check both GPT headers and arrays independently of the writer."""
    with path.open("rb") as image:
        return read_fixture_tables_handle(image)


def read_fixture_tables_handle(image):
    """Check both tables from the same already-open scratch image."""
    tables = []
    image.seek(0)
    mbr = image.read(SECTOR)
    if (mbr[510:] != b"\x55\xaa" or mbr[450] != 0xEE or
            struct.unpack_from("<II", mbr, 454) != (1, TOTAL_LBAS - 1)):
        raise ValueError("invalid protective MBR")
    for pos in (1, TOTAL_LBAS - 1):
        image.seek(pos * SECTOR)
        header = image.read(SECTOR)
        if len(header) != SECTOR or header[:8] != b"EFI PART":
            raise ValueError("missing GPT header")
        size, checksum = struct.unpack_from("<II", header, 12)
        if size != 92 or crc32(header[:16] + bytes(4) + header[20:size]) != checksum:
            raise ValueError("invalid GPT header checksum")
        current, alternate, first, last = struct.unpack_from("<QQQQ", header, 24)
        entry_lba, count, entry_size, checksum = struct.unpack_from("<QIII", header, 72)
        expected_lba = 2 if pos == 1 else TOTAL_LBAS - 33
        if (current, alternate, first, last, entry_lba, count, entry_size) != (
                pos, TOTAL_LBAS - pos if pos == 1 else 1, 34, LAST_USABLE,
                expected_lba, ENTRY_COUNT, ENTRY_SIZE):
            raise ValueError("unexpected GPT geometry")
        image.seek(entry_lba * SECTOR)
        entries = image.read(count * entry_size)
        if len(entries) != count * entry_size or crc32(entries) != checksum:
            raise ValueError("invalid GPT table checksum")
        tables.append(entries)
    if tables[0] != tables[1]:
        raise ValueError("GPT tables disagree")
    return tables[0]



def hash_range(path, lo, hi):
    with path.open("rb") as handle:
        handle.seek(lo)
        total = hi - lo
        digest = sha256()
        while total:
            chunk = handle.read(min(BLOCK, total))
            if not chunk:
                raise ValueError("short scratch image")
            digest.update(chunk)
            total -= len(chunk)
        return digest.hexdigest()


@dataclass(frozen=True)
class ScratchEspPlan:
    """Display/preview information for one disposable image, not write authority."""

    identity: tuple[int, int, int, int]
    partition_table_sha256: str
    byte_start: int = START
    byte_end_exclusive: int = END


def scratch_identity(image):
    info = os.fstat(image.fileno())
    if not stat.S_ISREG(info.st_mode):
        raise ValueError("scratch plan requires a regular fixture file")
    if info.st_size != IMAGE_SIZE:
        raise ValueError("unexpected scratch image size")
    return (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns)


def plan_fixture_extent(image):
    """Resolve preview geometry and capture the identity without writing bytes."""
    before = scratch_identity(image)
    table = read_fixture_tables_handle(image)
    if scratch_identity(image) != before:
        raise ValueError("scratch image changed during preview")
    entry = table[:ENTRY_SIZE]
    following = table[ENTRY_SIZE:2 * ENTRY_SIZE]
    if (entry[:16] != ESP_TYPE.bytes_le or
            struct.unpack_from("<QQ", entry, 32) != (ESP_FIRST, ESP_LAST) or
            following[:16] != DATA_TYPE.bytes_le or
            struct.unpack_from("<QQ", following, 32) != (ESP_LAST + 1, LAST_USABLE)):
        raise ValueError("unexpected scratch partition extents")
    return ScratchEspPlan(before, sha256(table).hexdigest())


def copy_fixture_extent(image, payload, plan):
    """Copy only into the explicitly matched disposable image previously previewed."""
    if len(payload) != END - START:
        raise ValueError("unexpected scratch ESP payload length")
    if plan_fixture_extent(image) != plan:
        raise ValueError("scratch image differs from the preview")
    image.seek(START)
    if image.write(payload) != END - START:
        raise OSError("short scratch ESP write")
    image.flush()


class EspScratchGuard(unittest.TestCase):
    def setUp(self):
        root = TemporaryDirectory(prefix="orbita-esp-test-")
        self.addCleanup(root.cleanup)
        directory = Path(root.name)
        self.target, self.neighbor = directory / "target.img", directory / "neighbor.img"
        self.neighbor.write_bytes(b"separate fixture")
        with self.target.open("xb") as disk:
            write_fixture_gpt(disk)
            for offset, marker in (
                (START - 16, b"before boundary"),
                (END, b"after boundary"),
                (END + 4096, b"data partition marker"),
            ):
                disk.seek(offset)
                disk.write(marker)

    def test_short_write_reports_failure_without_retries_or_outside_changes(self):
        count = 2 * SECTOR
        class ShortWriter:
            def __init__(self, file):
                self.file = file
                self.writes = []
                self.flushes = 0

            def __getattr__(self, name):
                return getattr(self.file, name)

            def write(self, data):
                self.writes.append((self.file.tell(), len(data)))
                return self.file.write(data[:count])

            def flush(self):
                self.flushes += 1
                self.file.flush()

        outside = (hash_range(self.target, 0, START),
                   hash_range(self.target, END, IMAGE_SIZE))
        remaining = hash_range(self.target, START + count, END)
        tables = read_fixture_tables(self.target)
        neighbor = self.neighbor.read_bytes()
        with self.target.open("r+b", buffering=0) as file:
            image = ShortWriter(file)
            with self.assertRaisesRegex(OSError, "^short scratch ESP write$"):
                copy_fixture_extent(image, b"p" * (END - START), plan_fixture_extent(image))
            self.assertEqual(image.writes, [(START, END - START)])
            self.assertEqual(image.flushes, 0)
            file.seek(START)
            self.assertEqual(file.read(count), b"p" * count)
        self.assertEqual(hash_range(self.target, START + count, END), remaining)
        self.assertEqual((hash_range(self.target, 0, START),
                          hash_range(self.target, END, IMAGE_SIZE)), outside)
        self.assertEqual(read_fixture_tables(self.target), tables)
        self.assertEqual(self.neighbor.read_bytes(), neighbor)

    def test_stale_plan_after_change_on_same_open_file_refuses_to_write(self):
        neighbor = self.neighbor.read_bytes()
        with self.target.open("r+b", buffering=0) as image:
            plan = plan_fixture_extent(image)
            image.seek(END + SECTOR)
            image.write(b"another local fixture edit")
            metadata = os.fstat(image.fileno())
            os.utime(image.fileno(), ns=(metadata.st_atime_ns, plan.identity[3] + 2_000_000_000))
            current = plan_fixture_extent(image)
            self.assertEqual(current.identity[:3], plan.identity[:3])
            self.assertNotEqual(current.identity[3], plan.identity[3])
            self.assertEqual(current.partition_table_sha256, plan.partition_table_sha256)
            after_edit = hash_range(self.target, 0, IMAGE_SIZE)
            with self.assertRaisesRegex(ValueError, "^scratch image differs from the preview$"):
                copy_fixture_extent(image, b"s" * (END - START), plan)
        self.assertEqual(hash_range(self.target, 0, IMAGE_SIZE), after_edit)
        self.assertEqual(self.neighbor.read_bytes(), neighbor)

    def test_flush_error_is_reported_after_copy_without_claiming_rollback(self):
        class FailingFlush:
            def __init__(self, target):
                self.target = target
                self.writes = []
                self.flushes = 0

            def __getattr__(self, name):
                return getattr(self.target, name)

            def write(self, payload):
                self.writes.append((self.target.tell(), len(payload)))
                return self.target.write(payload)

            def flush(self):
                self.flushes += 1
                raise OSError("fixture flush failed")

        payload = b"f" * (END - START)
        before = [hash_range(self.target, 0, START), hash_range(self.target, END, IMAGE_SIZE)]
        tables = read_fixture_tables(self.target)
        neighbor = self.neighbor.read_bytes()
        with self.target.open("r+b", buffering=0) as target:
            image = FailingFlush(target)
            plan = plan_fixture_extent(image)
            with self.assertRaisesRegex(OSError, "^fixture flush failed$"):
                copy_fixture_extent(image, payload, plan)
            self.assertEqual(image.writes, [(START, END - START)])
            self.assertEqual(image.flushes, 1)
            target.seek(START)
            self.assertEqual(target.read(END - START), payload)
        self.assertEqual([hash_range(self.target, 0, START),
                          hash_range(self.target, END, IMAGE_SIZE)], before)
        self.assertEqual(read_fixture_tables(self.target), tables)
        self.assertEqual(self.neighbor.read_bytes(), neighbor)

    def test_only_the_expected_extent_changes(self):
        prefix = hash_range(self.target, 0, START)
        suffix = hash_range(self.target, END, IMAGE_SIZE)
        table = read_fixture_tables(self.target)
        self.assertEqual(table[:16], ESP_TYPE.bytes_le)
        self.assertEqual(struct.unpack_from("<QQ", table, 32), (ESP_FIRST, ESP_LAST))
        self.assertEqual(table[ENTRY_SIZE:ENTRY_SIZE + 16], DATA_TYPE.bytes_le)
        self.assertEqual(struct.unpack_from("<QQ", table, ENTRY_SIZE + 32),
                         (ESP_LAST + 1, LAST_USABLE))
        payload = b"F" * (END - START)
        with self.target.open("r+b") as target:
            copy_fixture_extent(target, payload, plan_fixture_extent(target))
        self.assertEqual(hash_range(self.target, START, END), sha256(payload).hexdigest())
        self.assertEqual(hash_range(self.target, 0, START), prefix)
        self.assertEqual(hash_range(self.target, END, IMAGE_SIZE), suffix)
        self.assertEqual(self.neighbor.read_bytes(), b"separate fixture")
        self.assertEqual(read_fixture_tables(self.target), table)

    def test_corrupt_primary_and_backup_tables_are_rejected(self):
        for lba in (2, TOTAL_LBAS - 33):
            with self.subTest(lba=lba), self.target.open("r+b") as target:
                offset = lba * SECTOR + 32
                target.seek(offset)
                original = target.read(1)
                target.seek(offset)
                target.write(bytes([original[0] ^ 1]))
                target.flush()
                with self.assertRaisesRegex(ValueError, "table checksum"):
                    read_fixture_tables(self.target)
                target.seek(offset)
                target.write(original)
            read_fixture_tables(self.target)

    def test_gpt_writer_rejects_a_nonempty_fixture(self):
        with self.neighbor.open("r+b") as target:
            with self.assertRaisesRegex(ValueError, "must be empty"):
                write_fixture_gpt(target)
        self.assertEqual(self.neighbor.read_bytes(), b"separate fixture")

    def test_bad_payload_width_leaves_every_byte_intact(self):
        original = hash_range(self.target, 0, IMAGE_SIZE)
        for size in (END - START - 1, END - START + 1):
            with self.subTest(size=size), self.target.open("r+b") as target:
                with self.assertRaisesRegex(ValueError, "payload length"):
                    copy_fixture_extent(target, b"!" * size, plan_fixture_extent(target))
        self.assertEqual(hash_range(self.target, 0, IMAGE_SIZE), original)

    def test_preview_binds_same_size_neighbor_without_mutating_either_disk(self):
        with self.neighbor.open("r+b") as neighbor:
            neighbor.truncate(0)
            write_fixture_gpt(neighbor)
        targets = (self.target, self.neighbor)
        before = [hash_range(path, 0, IMAGE_SIZE) for path in targets]
        with self.target.open("rb") as target:
            plan = plan_fixture_extent(target)
        self.assertEqual((plan.byte_start, plan.byte_end_exclusive), (START, END))
        with self.neighbor.open("r+b") as wrong:
            with self.assertRaisesRegex(ValueError, "differs from the preview"):
                copy_fixture_extent(wrong, bytes(END - START), plan)
        self.assertEqual([hash_range(path, 0, IMAGE_SIZE) for path in targets], before)

    def test_wrong_image_size_is_rejected_before_copy(self):
        with self.target.open("r+b") as target:
            plan = plan_fixture_extent(target)
            target.truncate(IMAGE_SIZE - 1)
            original = hash_range(self.target, 0, IMAGE_SIZE - 1)
            with self.assertRaisesRegex(ValueError, "image size"):
                copy_fixture_extent(target, b"!" * (END - START), plan)
        self.assertEqual(hash_range(self.target, 0, IMAGE_SIZE - 1), original)
