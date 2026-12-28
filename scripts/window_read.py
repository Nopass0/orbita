"""Validate a completed, stepped read in one window job's serial trace."""
import re


def file_read(log, begin, end, *, expected=None, required=False):
    """Accept old synchronous firmware unless this test requires a stepped read."""
    prefix = "linux: Wayland file "
    if prefix not in log and not required:
        return None
    part = log[begin:end]
    record = re.search(r"^linux: Wayland file bytes=(\d+) max_bytes=(\d+) slices=(\d+) "
                       r"read_us=(\d+) max_us=(\d+)"
                       r"(?: full_bytes=(\d+) last_limit=(\d+) over_16ms=(\d+))?\r?$", part, re.M)
    transfer = re.search(r"^packages: read on demand bytes=(\d+) cluster=(\d+)\r?$", part, re.M)
    if (log.count(prefix) != 1 or not record or not transfer or transfer.end() > record.start()
            or part.count("packages: read on demand ") != 1):
        raise ValueError("missing, repeated or misplaced window read")
    size, limit, count, total, peak = map(int, record.groups()[:5])
    if (not size or size != int(transfer[1]) or int(transfer[2]) < 2
            or expected is not None and expected != size
            or not count or not peak <= total <= peak * count):
        raise ValueError("inconsistent window read counters")
    result = dict(bytes=size, max_bytes=limit, slices=count, read_us=total, max_us=peak)
    if record[6] is None:
        if limit != 512 * 1024 or not (count - 1) * limit < size <= count * limit:
            raise ValueError("invalid fixed transfer")
        return result
    full, last, slow = map(int, record.groups()[5:])
    minimum, initial = 32 * 1024, 128 * 1024
    # Incomplete FAT steps always transfer their full sector-aligned
    # budget. The exact short final step must be positive and fit.
    if (limit != 2 * 1024 * 1024 or not minimum <= last <= limit or last & (last - 1)
            or not 0 < size - full <= last or full % minimum
            or count == 1 and (full or last != initial)
            or count > 1 and not initial + (count - 2) * minimum <= full <= initial + (count - 2) * limit
            or not 0 <= slow <= count or bool(slow) != (peak > 16000)
            or slow and peak + (slow - 1) * 16001 > total
            or total > slow * peak + (count - slow) * 16000):
        raise ValueError("invalid adaptive transfer")
    return dict(result, full_bytes=full, last_limit=last, over_16ms=slow)
