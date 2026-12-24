"""Check wire evidence from the isolated C/C++ resolver fixture."""
from collections import Counter
from pathlib import Path
from sys import argv
import runpy


def validate(text):
    peer_path = Path(__file__).with_name("orbita-test-dns.py")
    fixture = runpy.run_path(str(peer_path))
    counts = Counter()
    transactions = 0
    for line in text.splitlines():
        if line == "FD_FIXTURE_DNS_ANSWER":
            transactions += 1
        elif line.startswith("FD_FIXTURE_DNS_DETAIL "):
            _, name, query_type, rcode, answers = line.split()
            counts[name, int(query_type), int(rcode), int(answers)] += 1
    if transactions != counts.total():
        raise ValueError("incomplete DNS transaction details")
    # The positive wire evidence for the two independent native processes,
    # not the total queries from every resolver feature of both fixtures.
    per_process = (
        ("orbita.test", 1, 0, 1), ("orbita.test", 28, 0, 1),
        ("orbita.lab.test", 1, 0, 1), ("orbita.lab.test", 28, 0, 1),
        ("2.2.0.10.in-addr.arpa", 12, 0, 1), (fixture["PTR6"], 12, 0, 1),
    )
    for fact in per_process:
        if counts[fact] != 2:
            raise ValueError(f"expected two independent DNS responses for {fact}; saw {counts[fact]}")
    # Other tests deliberately allow answers to be reused by the guest
    # resolver cache. Require their observed response shapes, not a total.
    required = (
        ("absolute", 1, 0, 1), ("order.test", 1, 0, 1),
        ("cache.test", 1, 0, 1), ("dnssec-edns.test", 1, 0, 2),
        ("negcache.test", 1, 3, 0), ("negdata.test", 1, 0, 0),
        ("ndots.test.lab.test", 1, 0, 1),
    )
    for fact in required:
        if not counts[fact]:
            raise ValueError(f"missing required DNS response for {fact}")
    return transactions


if __name__ == "__main__":
    print(f"Verified isolated C/C++ DNS answers by name, family and status ({validate(Path(argv[1]).read_text(encoding='utf-8'))} total transactions)")
