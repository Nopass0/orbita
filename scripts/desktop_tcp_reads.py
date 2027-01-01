"""Compare SCSI requests to the device counters on a private Files medium.

Published values are counts only. The command log, including offsets, stays
in the test directory. Count all requests between consent and the login form,
not just the initial verification, so the two independent byte totals agree.
"""
import desktop_usb as usb
import desktop_usb_reads as trace


WIDTHS = {128: "program_64k", 256: "program_128k", 512: "program_256k", 1024: "program_512k"}
FIELDS = ("commands", "program_commands", "program_bytes", *WIDTHS.values())


def collect(data, allocation, read_bytes):
    """Use the verified FAT extent, including the last partial cluster."""
    first, last = allocation["program"]
    stride = allocation["sectors_per_cluster"]
    begin = allocation["first_data_lba"] + (first - 2)*stride
    end = begin + (last + 1 - first)*stride
    if not usb.START <= begin < end <= usb.START + usb.SECTORS:
        raise ValueError("invalid program allocation")
    if not 0 < len(data) <= trace.MAX_BYTES:
        raise ValueError("invalid cold command log size")
    result = dict.fromkeys(FIELDS, 0)
    total = 0
    for index, row in enumerate(data.splitlines(keepends=True), 1):
        match = trace.READ.fullmatch(row)
        if not match or index > trace.MAX_COMMANDS:
            raise ValueError("invalid cold command record")
        lba, sectors = map(int, match.groups())
        if lba < usb.START or lba + sectors > usb.START + usb.SECTORS:
            raise ValueError("read outside the protected partition")
        inside = begin <= lba and lba + sectors <= end
        if sectors > 256 and (sectors not in WIDTHS or not inside):
            raise ValueError("unexpected large request")
        result["commands"] += 1
        total += sectors * 512
        if inside:
            result["program_commands"] += 1
            result["program_bytes"] += sectors * 512
            if sectors in WIDTHS:
                result[WIDTHS[sectors]] += 1
    if total != read_bytes:
        raise ValueError("trace and device read bytes disagree")
    return result


def checked(values, read_bytes, *, allow_quad, allow_wide=False):
    """Reject impossible aggregates and a large request on the control."""
    # Earlier reports with only the three smaller widths remain readable.
    if type(values) is dict and set(values) == set(FIELDS[:-1]) and not allow_wide:
        values = dict(values, program_512k=0)
    if (type(values) is not dict or set(values) != set(FIELDS)
            or any(type(v) is not int or v < 0 for v in values.values())
            or type(read_bytes) is not int or read_bytes % 512 or read_bytes <= 0):
        raise ValueError("invalid cold command metrics")
    commands, count, size = (values[k] for k in FIELDS[:3])
    rest = commands - count
    small = count - sum(values[k] for k in WIDTHS.values())
    leftover = size//512 - sum(n * values[k] for n, k in WIDTHS.items())
    if (not 0 < count <= commands <= trace.MAX_COMMANDS
            or size % 512 or not small <= leftover <= small*255
            or not rest*512 <= read_bytes-size <= rest*256*512
            or not allow_quad and values["program_256k"]
            or not (allow_quad and allow_wide) and values["program_512k"]):
        raise ValueError("inconsistent cold command metrics")
    return {"scsi_" + k: values[k] for k in FIELDS}
