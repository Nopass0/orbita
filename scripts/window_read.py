"""Validate a completed, stepped read in one window job's serial trace."""
import re


def file_read(log, begin, end, *, expected=None, required=False):
    """Accept old synchronous firmware unless this test requires a stepped read."""
    prefix = "linux: Wayland file "
    if prefix not in log and not required:
        return None
    part = log[begin:end]
    record = re.search(r"^linux: Wayland file bytes=(\d+) max_bytes=(\d+) slices=(\d+) "
                       r"read_us=(\d+) max_us=(\d+)\r?$", part, re.M)
    transfer = re.search(r"^packages: read on demand bytes=(\d+) cluster=(\d+)\r?$", part, re.M)
    if (log.count(prefix) != 1 or not record or not transfer or transfer.end() > record.start()
            or part.count("packages: read on demand ") != 1):
        raise ValueError("missing, repeated or misplaced window read")
    size, limit, count, total, peak = map(int, record.groups())
    if (not size or size != int(transfer[1]) or int(transfer[2]) < 2
            or expected is not None and expected != size
            or limit != 512 * 1024 or not (count - 1) * limit < size <= count * limit
            or not peak <= total <= peak * count):
        raise ValueError("inconsistent window read counters")
    return dict(bytes=size, max_bytes=limit, slices=count, read_us=total, max_us=peak)
