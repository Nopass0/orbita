"""Verify one ELF profile's measured package costs against its pinned artifacts."""
import re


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
