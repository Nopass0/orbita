"""Verify the exact query portfolio of the private C/C++ QEMU test peer."""
from collections import Counter
from pathlib import Path
import sys

PREFIX = "FD_FIXTURE_DNS_ANSWER "
# Each language checks three named lookups and one reverse lookup. The
# current resolver requests both A and AAAA for a named lookup.
EXPECTED = {
    "standard": Counter({"5399 1 orbita.test": 6, "5399 28 orbita.test": 6,
                         "5399 12 2.2.0.10.in-addr.arpa": 2}),
    # The opt-in program additionally resolves the name across the default
    # and explicit-resolver phases; the exact counts cover the boot flow.
    "default": Counter({"53 1 orbita.test": 3, "53 28 orbita.test": 3,
                        "5399 1 orbita.test": 7, "5399 28 orbita.test": 7,
                        "5399 12 2.2.0.10.in-addr.arpa": 2}),
}


def check(profile, lines):
    expected = EXPECTED[profile]
    observed = Counter(
        line.removeprefix(PREFIX).rstrip("\r\n")
        for line in lines
        if line.startswith(PREFIX) or line.rstrip("\r\n") == PREFIX.rstrip()
    )
    if observed != expected:
        raise ValueError(f"{profile} FD fixture DNS questions differ: expected {dict(expected)}, got {dict(observed)}")


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in EXPECTED:
        raise SystemExit("Usage: check-fd-dns-fixture.py standard|default PEER_LOG")
    profile = sys.argv[1]
    try:
        with Path(sys.argv[2]).open(encoding="utf-8") as log:
            check(profile, log)
    except ValueError as error:
        raise SystemExit(str(error)) from error
    print(f"Verified exact isolated C/C++ DNS questions for {profile}: "
          f"{sum(EXPECTED[profile].values())} answers")
