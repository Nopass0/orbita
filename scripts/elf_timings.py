"""Verify one ELF profile's measured package costs against its pinned artifacts."""
import re
from pathlib import Path


def package_timings(log, profile, catalog):
    package_lines = [line for line in log.splitlines() if line.startswith("[app] elf: packages ")]
    if not package_lines:
        return None
    if len(package_lines) != 1:
        raise ValueError("unexpected number of package timings")
    packages = re.fullmatch(
        r"\[app\] elf: packages count=(\d{1,5}) bytes=(\d{1,12}) verify_us=(\d{1,16}) "
        r"unpack_us=(\d{1,16}) prepare_us=(\d{1,16}) slowest=([a-z0-9+._-]{1,96}) "
        r"slowest_us=(\d{1,16})", package_lines[0], re.ASCII)
    if not packages:
        raise ValueError("invalid package timing fields")
    count, length, verify, unpack, prepare, slowest, cost = packages.groups()
    pins = {}
    for name, size, _, _ in catalog([profile]):
        if name in pins:
            raise ValueError("duplicate package identifier")
        pins[name] = size
    if (int(count) != len(pins) or int(length) != sum(pins.values()) or slowest not in pins
            or int(cost) > int(unpack)):
        raise ValueError("inconsistent package timing")
    return dict(profile=profile, count=int(count), bytes=int(length), verify_us=int(verify),
                unpack_us=int(unpack), prepare_us=int(prepare), slowest=slowest,
                slowest_us=int(cost))


def ready_timings(log, catalog):
    """Distinguish a prepared mount from ordinary decompression and its costs."""
    lines = [line for line in log.splitlines() if line.startswith("[app] elf: ready ")]
    if (len(lines) != 1 or "[app] elf: packages " in log or "[app] elf: browser engine=" in log):
        raise ValueError("expected one ready profile without unrelated counters")
    timing = re.fullmatch(
        r"\[app\] elf: ready profile=telegram count=(\d{1,5}) bytes=(\d{1,12}) mount_us=(\d{1,16})",
        lines[0])
    if not timing:
        raise ValueError("invalid prepared profile timing")
    count, size, micros = map(int, timing.groups())
    pin = Path(__file__).resolve().parents[1] / "crates/orbita-linux-abi/profiles/telegram.lock"
    body = int(pin.read_text(encoding="ascii").split()[0])
    blocks = (body + 262143) // 262144
    if size != body + 48 + 32 * blocks or count != len(list(catalog(["telegram"]))):
        raise ValueError("prepared profile size or number of inputs changed")
    return dict(profile="telegram", prepared=True, count=count, bytes=size, mount_us=micros)
