"""Validate the local worker archive on stdin without extracting or executing it.

The Rust builder supplies its own closed member list. This structural check
complements the guest's independent parser. It does not authenticate binaries.
"""

import sys
import zlib

BLOCK = 512
MAX_INPUT = 64 << 20
MAX_DATA = 192 << 20
MAX_ENTRY = 64 << 20


def require(ok):
    if not ok:
        raise ValueError("unexpected V8 worker archive")


def read_worker(source, expected, compact=None):
    """Read a single bounded gzip stream, including its gzip CRC and EOF."""
    require(expected and expected[0] == "home/v8" and len(expected) == 20)
    if compact is not None:
        require(len(compact) == 6 and compact[:2] == expected[:2] and compact[2] != expected[2])
    unpacker = zlib.decompressobj(zlib.MAX_WBITS + 16)
    compressed = 0

    def chunk(size):
        nonlocal compressed
        block = bytearray()
        while len(block) < size and not unpacker.eof:
            data = unpacker.unconsumed_tail
            if not data:
                data = source.read(1 << 16)
                compressed += len(data)
                require(data and compressed <= MAX_INPUT)
            block.extend(unpacker.decompress(data, max_length=size - len(block)))
        return block

    def octal(data):
        digits = data.partition(b"\0")[0]
        require(digits and all(48 <= v <= 55 for v in digits))
        return int(digits, 8)

    total = 0
    index = 0
    while index < len(expected):
        header = chunk(BLOCK)
        require(len(header) == BLOCK)
        # The lists share exactly the executable and loader. Select once
        # at the first different library and require that entire suffix.
        if index == 2 and compact and header[:100] == compact[2].encode("ascii").ljust(100, b"\0"):
            expected = compact
        name = expected[index]
        index += 1
        require(header[:100] == name.encode("ascii").ljust(100, b"\0"))
        require(header[156] == ord("0") and not any(header[157:257]))
        require(header[257:263] == b"ustar\0" and not any(header[345:500]))
        checksum = octal(header[148:156])
        header[148:156] = b" " * 8
        require(sum(header) == checksum)
        length = octal(header[124:136])
        total += length
        require(64 <= length <= MAX_ENTRY and total <= MAX_DATA)
        ident = chunk(64)
        require(len(ident) == 64 and ident[:7] == b"\x7fELF\x02\x01\x01")
        require(ident[16:20] == b"\x03\x00\x3e\x00")
        remaining = length - 64
        while remaining:
            n = min(remaining, 1 << 16)
            require(len(chunk(n)) == n)
            remaining -= n
        padding = -length % BLOCK
        require(chunk(padding) == bytes(padding))
    end = chunk(12 * 1024 + 1)
    require(2 * BLOCK <= len(end) <= 12 * 1024 and not len(end) % BLOCK)
    require(not any(end) and unpacker.eof and not unpacker.unused_data)
    require(not source.read(1))


if __name__ == "__main__":
    try:
        require(len(sys.argv) in (21, 27))
        read_worker(sys.stdin.buffer, sys.argv[1:21], sys.argv[21:] or None)
    except (ValueError, zlib.error, OSError):
        sys.exit("invalid worker, expected the exact v8-fixture.py --worker or --worker-15 contents")
