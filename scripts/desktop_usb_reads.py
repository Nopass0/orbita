"""Host-only read accounting for one fixed offline desktop medium.

The browser report retains aggregates and the last twelve requests. The
installer comparison also counts bounded file-relative command ranges.
A SCSI read is a request. It cannot establish
consumption by one client or confirm a visible window.
"""
from collections import deque
import hashlib
import re

import desktop_usb as disk
import desktop_usb_index as placement


READ = re.compile(rb"scsi_disk_dma_command_READ Read \(sector (0|[1-9][0-9]{0,5}), count ([1-9][0-9]{0,2}|1024)\)\n")
MAX_BYTES = 4 << 20
MAX_COMMANDS = 65536


def summarize(data, window, layout, names, sectors, reads, *, widths=False):
    """Use the verified cluster allocation, including a file's final padding."""
    if (not 1 <= len(names) <= 32 or len(data) > MAX_BYTES or type(reads) is not int
            or reads < 0 or reads % 512 or window is not None and
            (type(window) is not int or not 0 <= window <= len(data)
             or window and data[window - 1] != 10)):
        raise ValueError("invalid read profile bounds")
    spc = layout["sectors_per_cluster"]
    first = layout["first_data_lba"]
    files = []
    for name in names:
        begin, end = layout[name]
        files.append(dict(lba=first+(begin-2)*spc, sectors=(end+1-begin)*spc, commands=0, requested=0))
    # Slot zero includes FAT, directories and commands spanning file boundaries.
    other = dict(commands=0, requested=0)
    if widths:
        if sum(f["sectors"] for f in files) > min(sectors, disk.LARGE_SECTORS):
            raise ValueError("invalid USB coverage geometry")
        coverage = [bytearray(f["sectors"]) for f in files]
        for file in (*files, other):
            file["commands_128k"] = 0
    last = deque(maxlen=12)
    total = offset = 0
    for index, row in enumerate(data.splitlines(keepends=True), 1):
        match = READ.fullmatch(row)
        if not match or index > MAX_COMMANDS:
            raise ValueError("invalid or excessive USB read trace")
        lba, count = map(int, match.groups())
        if count > 256 or lba < disk.START or lba+count > disk.START+sectors:
            raise ValueError("read outside the protected partition")
        offset += len(row)
        total += count
        if window is not None and offset > window:
            continue
        for slot, file in enumerate(files, 1):
            if file["lba"] <= lba and lba+count <= file["lba"]+file["sectors"]:
                if widths:
                    start = lba - file["lba"]
                    coverage[slot-1][start:start+count] = bytes([1])*count
                last.append([slot, lba-file["lba"], count])
                break
        else:
            file = other
            last.append([0, 0, count])
        if widths and count == 256:
            file["commands_128k"] += 1
        file["commands"] += 1
        file["requested"] += count
    if widths:
        for file, bitmap in zip(files, coverage, strict=True):
            file.update(unique_sectors=bitmap.count(1), coverage_sha256=hashlib.sha256(bitmap).hexdigest())
    if reads and not total:
        raise ValueError("missing USB read trace")
    return dict(window_observed=window is not None, files=files, other=other, tail=list(last),
                all_requested_bytes=total*512, matches_device_bytes=total*512 == reads)


class Trace:
    def __init__(self, root):
        self.path = root / "usb-reads.trace"
        self.begin = self.position()
        self.window = None

    def position(self):
        # Defer missing trace errors until after the application evidence.
        return self.path.stat().st_size if self.path.is_file() else 0

    def first_window(self):
        self.window = self.position() - self.begin

    def finish(self):
        self.size = self.position() - self.begin

    def snapshot(self):
        """Return the exact bounded host trace only to local accounting code."""
        if not 0 <= self.size <= MAX_BYTES:
            raise ValueError("invalid USB trace size")
        if not self.path.is_file():
            raise ValueError("missing USB read trace")
        with self.path.open("rb") as stream:
            stream.seek(self.begin)
            data = stream.read(self.size)
        if len(data) != self.size:
            raise ValueError("truncated USB read trace")
        return data

    def result(self, pins, sectors, reads, *, widths=False):
        data = self.snapshot()
        # Run only after capture and readback. Do not access the program
        # or filesystem during launch, or add per-sample QMP commands.
        files = {name: (name, pin[0]) for name, pin in pins.items()}
        layout = placement.allocation_for(self.path.parent / "packages.img", files, sectors=sectors)
        return summarize(data, self.window, layout, list(files), sectors, reads, widths=widths)
