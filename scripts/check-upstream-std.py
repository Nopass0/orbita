"""Check the native std package's observable results in an Orbita serial log."""
import argparse
from pathlib import Path


VECTOR_BOOT = "Orbita OS: user vector state "
VECTOR_TRIAL = "[app] upstream std: AVX_STATE_"


def verify_vectors(log):
    """Match the real SDK test to the state the kernel selected on this CPU."""
    modes = {
        "avx=false avx2=false xcr0=off": "SKIP",
        "avx=true avx2=false xcr0=7": "PASS",
        "avx=true avx2=true xcr0=7": "PASS",
    }
    active = [line.removeprefix(VECTOR_BOOT) for line in log.splitlines()
              if line.startswith(VECTOR_BOOT)]
    if len(active) != 1 or active[0] not in modes:
        raise ValueError("missing or inconsistent kernel vector mode")
    trial = [line.removeprefix(VECTOR_TRIAL) for line in log.splitlines()
             if line.startswith(VECTOR_TRIAL)]
    if trial != [modes[active[0]]]:
        raise ValueError("user thread probe disagrees with the kernel vector mode")


def verify(log):
    markers = (
        "UEFI entry reached",
        "Orbita OS: user vector state ",
        "upstream std: invalid RNG requests left memory unchanged",
        "upstream std: serde_json, HashMap, streaming file and UTF-8 passed",
        "upstream std: Postcard exact bytes and truncated-input rejection passed",
        "upstream std: Unicode grapheme offsets and terminal column clipping passed",
        "upstream std: SmallVec Write, heap spill and capacity rejection passed",
        "upstream std: Bytes mixed-endian framing, shared slice and Read passed",
        "upstream std: BufReader logical seek, CRLF, split UTF-8 and EOF passed",
        "upstream std: whole-file replace, empty write and path errors passed",
        "upstream std: write-only open preserves the tail and differs from append",
        "upstream std: existing-file append follows EOF across handles",
        "upstream std: BufWriter flush and into_inner preserve append bytes",
        "upstream std: append-or-create preserves bytes and per-handle cursor",
        "upstream std: writable File, access checks and descriptor limit passed",
        "upstream std: io::copy preserved ranges and exact binary bytes",
        "upstream std: chained I/O preserved a partial write, read errors and vector bounds",
        "upstream std: write_vectored preserved order, exact bytes and cursor",
        "upstream std: directory listing, metadata, copy and removal passed",
        "upstream std: advisory file locks passed",
        "upstream std: child pid, cwd, environment and separate output passed",
        "[app] upstream std: AVX_STATE_",
        "upstream std: thread preemption, TLS, condvar and join passed",
        "upstream std: Mutex, Once, RwLock and Condvar passed",
        "upstream std: native x87 math bindings and extended functions passed",
        "upstream std: env overrides and process cwd passed",
        "upstream std: argv and environment from PROCESS_START passed",
        "upstream std: relative canonicalize returns an absolute path",
        "upstream std: console input",
        "upstream std: TcpStream connect, write, read and shutdown passed",
        "upstream std: TCP half-close, cloned endpoints and EOF passed",
        "upstream std: TcpListener bind, accept and loopback exchange passed",
        "upstream std: UdpSocket bind, send_to, recv_from and connect passed",
        "upstream std: socket timeouts, nonblocking and peek passed",
        "upstream std: socket TTL options passed",
        "upstream std: UdpSocket multicast join, send and receive passed",
        "upstream std: numeric host lookup passed",
        "upstream std: DNS name resolution passed",
        "upstream std: resolv.conf nameserver and lookup_host passed",
        "upstream std: lookup_host AAAA, search/ndots and TCP fallback passed",
        "upstream std: PROCESS_SPAWN child exit code and parent restore passed",
        "upstream std: collections, channels, sync and formatting conformance passed",
        "upstream std: SystemTime from RTC and Instant passed",
        "upstream std: SHA-256 exact vectors and streaming chunks passed",
        "upstream std: elapsed=",
        "autorun3 std-demo exit=0 ring3",
    )
    for marker in markers:
        if log.count(marker) != 1:
            raise ValueError(f"expected one occurrence of {marker!r}")
    for marker in (
        "upstream std: abort hook reached",
        "autorun3 std-abort exit=134 ring3",
        "upstream std: allocation, growth, release and exhaustion passed",
        "autorun3 std-exit exit=37 ring3",
        "libraries: Clap argument validation and Chrono UTC passed",
        "libraries: Rayon two worker matrix partitions passed",
        "libraries: Rayon workers and Itertools windows passed",
        "libraries: Tokio workers, timer, channel, filesystem and Serde passed",
        "autorun3 std-libraries exit=0 ring3",
    ):
        if log.count(marker) != 1:
            raise ValueError(f"expected one occurrence of {marker!r}")
    if "TLS entropy from " in log:
        if ("upstream std: kernel RNG and getrandom filled guarded buffers" not in log
                or "upstream std: secure entropy unavailable" in log):
            raise ValueError("SDK random provider did not use the seeded kernel")
    elif "no secure entropy, HTTPS disabled" in log:
        if ("upstream std: secure entropy unavailable, both providers refused" not in log
                or "upstream std: kernel RNG and getrandom filled" in log):
            raise ValueError("SDK random provider did not report missing entropy")
    verify_vectors(log)
    positions = [log.index(marker) for marker in markers]
    if positions != sorted(positions):
        raise ValueError("unexpected order of guest std markers")
    if "autorun std-demo exit=" in log or "PANIC:" in log or "[panic]" in log:
        raise ValueError("unexpected legacy execution or guest panic")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("serial", type=Path)
    args = parser.parse_args()
    try:
        verify(args.serial.read_text(errors="replace"))
    except (OSError, ValueError) as exc:
        parser.exit(1, f"{exc}\n")
    print("Upstream std passed in Orbita ring 3")
