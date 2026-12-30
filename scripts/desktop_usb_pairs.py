"""Allowed Files comparisons for the fixed-size protected USB volume."""
from dataclasses import dataclass
import re
import sys


@dataclass(frozen=True)
class Pair:
    """Only the flags under extra differ from the named control."""

    extra: str
    control: str = "base"
    common: str = ""
    switch: str = ""
    profile: bool = False


OWNER = "desktop-owner-gdtr"
COW = "desktop-private-fork"
MEDIA = "desktop-media-gdtr"
BOTH = f"{OWNER},{COW}"
FAST = "desktop-usb-fast"
RELEASE = "desktop-usb-release"
# Freeze the control once the measured option ships. Using RELEASE on both
# sides would silently compare the new endpoint policy to itself.
BEFORE_PORT = f"{FAST},desktop-r128-seq,desktop-worker-series,desktop-tcp-pair"
RELEASE_FULL = "release-full"
PAIR_PORT = "release-pair-port"
THREAD_STACKS = "release-thread-stacks"
RX128_NEAR = "release-rx128-near"
INITIAL_PAINT = "release-initial-paint"
ARCHIVE_BOTH = "release-archive-both"
COMBINED = "base-gdtr-cow-media"
WITH_AP = COMBINED + "-smp"
FAST_FULL = "fast-full"
FAST_INDEX = "fast-index"
INDEX_POLICIES = (FAST_FULL, FAST_INDEX)
FAST_READS = "fast-index-reads"
ARCHIVE_TRIALS = (FAST_INDEX, FAST_READS)
ARCHIVE_MODES = (FAST_FULL, *ARCHIVE_TRIALS)
FAST_PORT = "fast-port"
FAST_WORKER = "fast-worker"
FAST_SERIES = "fast-worker-series"
FAST_ARCHIVE_PAIR = "fast-archive-pair"
FAST_ARCHIVE_QUAD = "fast-archive-quad"
FAST_FORK_SCALAR = "fast-fork-scalar"
FAST_ARCHIVE_LINKS = "fast-archive-links"
FAST_R128_SEQ = "fast-r128-seq"
FAST_SEQ_WORKER = "fast-seq-worker"
SEQ_WORKER_AP = FAST_SEQ_WORKER + "-smp"
ARCHIVE_BOTH_AP = ARCHIVE_BOTH + "-smp"
PAIR_PORT_AP = PAIR_PORT + "-smp"
THREAD_STACKS_AP = THREAD_STACKS + "-smp"
SMP_PAIRS = {WITH_AP: COMBINED, SEQ_WORKER_AP: FAST_SEQ_WORKER,
             ARCHIVE_BOTH_AP: ARCHIVE_BOTH, PAIR_PORT_AP: PAIR_PORT,
             THREAD_STACKS_AP: THREAD_STACKS}
FULL_TRIALS = (FAST_PORT, FAST_WORKER, FAST_SERIES, FAST_ARCHIVE_PAIR, FAST_ARCHIVE_QUAD,
               FAST_FORK_SCALAR, FAST_ARCHIVE_LINKS, FAST_R128_SEQ, FAST_SEQ_WORKER, RX128_NEAR,
               INITIAL_PAINT, ARCHIVE_BOTH, PAIR_PORT, THREAD_STACKS)

# All names are internal constants. The caller can only select one row.
# Compact media have their own disk, command and acceptance criteria.
PAIRS = {
    "cow": Pair(COW),
    "gdtr": Pair(OWNER),
    "gdtr-cow": Pair(BOTH),
    "usb-pair": Pair("desktop-usb-pair", switch="--usb-pair"),
    "usb-profile": Pair("desktop-usb-profile", profile=True),
    "usb-work": Pair("desktop-usb-work", profile=True),
    "usb-reader": Pair("desktop-source-reader-root", "usb-profile", "desktop-usb-profile",
                       "--reader-pair", True),
    "usb-touch": Pair("desktop-usb-touch", "usb-work", "desktop-usb-work", "--touch-pair", True),
    "usb-local": Pair("desktop-local-frame", "usb-work", "desktop-local-profile", "--local-pair", True),
    "usb-rx32": Pair("desktop-rx32", "usb-work", "desktop-group-profile", "--group-pair", True),
    "usb-csw": Pair("desktop-usb-csw", "usb-work", "desktop-csw-profile", "--csw-pair", True),
    "usb-r128": Pair("desktop-r128", "usb-work", "desktop-r128-profile", "--r128-pair", True),
    "media-gdtr": Pair(MEDIA),
    "gdtr-cow-media": Pair(MEDIA, "gdtr-cow", BOTH),
    COMBINED: Pair(FAST, switch="--base-media-pair"),
    FAST_INDEX: Pair("desktop-usb-index", FAST_FULL, FAST, "--fast-index-pair"),
    FAST_READS: Pair("desktop-usb-index-reads", FAST_INDEX, FAST + ",desktop-usb-index", "--index-reads-pair"),
    FAST_PORT: Pair("desktop-usb-port", FAST_FULL, FAST, "--fast-port-pair"),
    FAST_WORKER: Pair("desktop-worker-budget", FAST_FULL, FAST, "--fast-worker-pair"),
    FAST_SERIES: Pair("desktop-worker-series", FAST_FULL, FAST, "--fast-worker-series"),
    FAST_ARCHIVE_PAIR: Pair("desktop-usb-pair", FAST_FULL, FAST, "--fast-archive-pair"),
    FAST_ARCHIVE_QUAD: Pair("desktop-usb-quad", FAST_FULL, FAST, "--fast-archive-quad"),
    FAST_FORK_SCALAR: Pair("desktop-fork-scalar", FAST_FULL, FAST, "--fast-fork-scalar"),
    FAST_SEQ_WORKER: Pair("desktop-r128-seq,desktop-worker-series", FAST_FULL, FAST, "--fast-seq-worker"),
    ARCHIVE_BOTH: Pair("desktop-usb-archive-both", RELEASE_FULL, RELEASE, "--release-archive-both"),
    THREAD_STACKS: Pair("desktop-thread-stacks", RELEASE_FULL, RELEASE, "--release-thread-stacks"),
    PAIR_PORT: Pair("desktop-usb-pair-port", RELEASE_FULL, BEFORE_PORT, "--release-pair-port"),
    RX128_NEAR: Pair("desktop-rx128-near", RELEASE_FULL, RELEASE, "--release-rx128-near"),
    INITIAL_PAINT: Pair("desktop-initial-paint", RELEASE_FULL, RELEASE, "--release-initial-paint"),
    FAST_R128_SEQ: Pair("desktop-r128-seq", FAST_FULL, FAST, "--fast-r128-seq"),
    FAST_ARCHIVE_LINKS: Pair("desktop-usb-links", FAST_FULL, FAST, "--fast-archive-links"),
}

FULL_CONTROLS = tuple(dict.fromkeys(PAIRS[trial].control for trial in FULL_TRIALS))
MEASURED = tuple(name for name, pair in PAIRS.items() if pair.profile)
MEDIA_POLICIES = tuple(name for name, pair in PAIRS.items()
                       if name in FULL_TRIALS or pair.extra == FAST or MEDIA in pair.extra.split(","))


def ap_supported(flags):
    """A second series requires one measured full-image switch, on both sides."""
    return any(flags == {PAIRS[name].switch} for name in SMP_PAIRS.values())


def lookup(name):
    if name not in PAIRS:
        raise ValueError("unknown release variant")
    return PAIRS[name]


def fields(name):
    """Emit literal fields for Bash read. The optional second series
    uses the same two EFI images, with separate labels and receipts."""
    series = 2 if name in SMP_PAIRS else 1
    name = SMP_PAIRS.get(name, name)
    pair = lookup(name)
    scope = "both" if pair.control in MEASURED else "trial" if pair.profile else "-"
    return (name, pair.control, pair.common or "-", pair.extra, pair.switch or "-", scope, str(series))


def valid_sample(name, switches, *, profile, full, run):
    """Both sides of a matched probe need its exact command-line option."""
    for trial in FULL_TRIALS:
        option = PAIRS[trial].switch
        if name == trial or option in switches:
            return (name in (PAIRS[trial].control, trial) and run and full is True and not profile
                    and switches == {option})
    if name in ARCHIVE_MODES or any(PAIRS[v].switch in switches for v in ARCHIVE_TRIALS):
        return (run and not profile and full is (name == FAST_FULL)
                and any(name in (v, PAIRS[v].control) and switches == {PAIRS[v].switch}
                        for v in ARCHIVE_TRIALS))
    if (profile or switches or name in MEDIA_POLICIES) and not (full and run):
        return False
    if name is None:
        return not switches
    if (name != "base" and name not in PAIRS) or profile != (name in MEASURED):
        return False
    required = "" if name == "base" else PAIRS[name].switch
    if not switches:
        return not required
    return (len(switches) == 1 and
            any(pair.switch and pair.switch in switches and name in (pair.control, trial)
                for trial, pair in PAIRS.items()))


SMP = "Orbita OS: smp "


def topology(cpus):
    if type(cpus) is not int or cpus not in (1, 2):
        raise ValueError("unsupported desktop comparison CPU count")
    return dict(cpus=cpus, bsp_apic_id=0, firmware_aps=cpus - 1, workers=cpus - 1,
                completed=2 if cpus == 2 else 0, foreign_cpus=cpus - 1)


def confirm(before, after, cpus):
    """Use only fixed kernel boot receipts, before the program is selected."""
    expected = topology(cpus)
    lines = [line for line in before.splitlines(keepends=True) if line.startswith(SMP)]
    if (not after.startswith(before) or len(lines) != after.count(SMP)
            or len(lines) != cpus + 1 or any(not s.endswith("\n") for s in lines)):
        raise ValueError("missing, late or duplicate SMP receipts")
    start, ready, *test = [s[len(SMP):].removesuffix("\n").removesuffix("\r") for s in lines]
    # CPUID reports package capacity, not the number of online CPUs.
    if (not re.fullmatch(r"started_cpus=1 package_apic_id_capacity=(?:unknown|[1-9][0-9]{0,2}) "
                         r"initial_apic_id=0 htt_flag=(?:true|false)", start)
            or ready != f"AP bring-up started_cpus={cpus} firmware_aps={cpus - 1}"
            or cpus == 2 and test != [
                "parallel self-test workers=1 completed=2 foreign_cpus=1 checksum_ok=true"]):
        raise ValueError("unconfirmed BSP, AP start or foreign work")
    return expected


def check_evidence(value, cpus):
    expected = topology(cpus)
    if type(value) is not dict or value != expected or any(type(n) is not int for n in value.values()):
        raise ValueError("unmatched desktop CPU evidence")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("expected one USB comparison")
    print(*fields(sys.argv[1]))
