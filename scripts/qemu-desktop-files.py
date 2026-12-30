#!/usr/bin/env python3
"""Prove live shell, static Linux and Win64 file exchange on Orbita.

Build the package disk with scripts/fixtures/desktop-files/build.py. A fresh
challenge is not known to either application at build time. Neither program
receives it as an argument or via stdin. Capture the terminal after each
native invocation, and open the independent home disk to verify every file.
With --reboot a second instance boots with clean firmware and the same
home disk. Only the Linux command runs in the first boot.
"""
import json
import re
import secrets
import subprocess

from gui_fixture import actions, arguments, gui, run
from orbita_disk import create


def inspect(disk, raw_pe=False):
    if disk.stat().st_size != 4 * 1024 * 1024:
        raise ValueError("use the dedicated desktop-files package disk")
    windows = "winhome.exe" if raw_pe else "winhome.orbimg"
    listing = subprocess.check_output(["mdir", "-b", "-i", disk, "::/pkg/"],
                                      text=True, timeout=10).splitlines()
    if sorted(listing) != ["::/pkg/linhome.orbimg", f"::/pkg/{windows}"]:
        raise ValueError(f"unexpected package contents {listing!r}")
    for name, kind in [("linhome.orbimg", 1), (windows, 3)]:
        data = subprocess.check_output(["mcopy", "-i", disk, f"::/pkg/{name}", "-"], timeout=10)
        if name.endswith(".exe"):
            offset = int.from_bytes(data[60:64], "little")
            header = data[offset:offset + 96]
            if (data[:2] != b"MZ" or header[:6] != b"PE\0\0\x64\x86"
                    or header[24:26] != b"\x0b\x02" or header[92:94] != b"\x03\0"):
                raise ValueError("expected an x86-64 PE32+ console executable")
        elif data[:12] != b"ORBIMG\x02\x01" + kind.to_bytes(4, "little"):
            raise ValueError(f"unexpected console image: {name}")
    return f"/pkg/{windows}", len(data) if raw_pe else None


def stack_results(log, exits, results, mode):
    pattern = (r"v2-stack: pid=(\d+) initial_bytes=(\d+) committed_bytes=(\d+) "
               r"faults=(\d+) install_us=(\d+) setup_us=(\d+)")
    reports = list(re.finditer(pattern, log))
    if mode not in ("eager", "demand") or len(reports) != 2 or log.count("v2-stack:") != 2:
        raise AssertionError("expected two measured x64 stacks")
    lower = 0
    # The initial suffix, two user touches, then disjoint kernel reads,
    # writable checks and copyouts. No user fault may hide a missing copyout.
    for report, end, groups, minimum in zip(reports, exits, (13, 6), (16, 11)):
        row = results[end[1]]
        pid, initial, committed, faults, install, setup = map(int, report.groups())
        actual = (initial, committed, faults)
        expected = (32768, groups * 32768, 2) if mode == "demand" else (2 << 20, 2 << 20, 0)
        if (not lower <= report.start() < end.start() or pid != row["pid"]
                or row["calls"] < minimum or actual != expected or install > setup):
            raise AssertionError(f"{end[1]} {mode} stack mismatch: {report[0]}, {row!r}")
        row.update(initial_bytes=initial, committed_bytes=committed, faults=faults,
                   install_us=install, setup_us=setup)
        lower = end.end()


def check(log, pe_bytes=None, stack_profile=None, *, second=None):
    errors = ["PANIC:", "Exception Type", "paging: rejected unowned frame",
              "native: Windows rejected service=", "native: unsupported syscall"]
    boots = [log] if second is None else [log, second]
    for boot in boots:
        if boot.count("UEFI entry reached") != 1 or any(s in boot for s in errors):
            raise AssertionError("expected one clean Orbita boot per log")
    pattern = (r"native: (Linux|Windows) ring3 pid=(\d+) calls=(\d+) exit=(-?\d+) "
               r"load_ms=(\d+) run_ms=(\d+) peak_threads=(\d+) unknown=(\d+)")
    if second is not None:
        # PIDs may start at the same number after a restart. Never accept
        # an empty reboot plus both commands in the first guest, or a PE
        # fetched in the earlier process.
        for boot, kind in zip(boots, ("Linux", "Windows")):
            matches = list(re.finditer(pattern, boot))
            if (len(matches) != 1 or matches[0][1] != kind
                    or matches[0].start() < boot.index("UEFI entry reached")):
                raise AssertionError(f"expected only {kind} in this boot")
            if pe_bytes is not None and (boot.count("packages: read on demand") != 1
                                         or boot.count(" console bytes=") != 1):
                raise AssertionError("expected one program read and mapping per boot")
            if stack_profile and boot.count("v2-stack:") != 1:
                raise AssertionError("expected one stack report per boot")
        log = "\n".join(boots)
    rows = re.findall(pattern, log)
    if ([r[0] for r in rows] != ["Linux", "Windows"]
            or (second is None and rows[0][1] == rows[1][1])):
        raise AssertionError(f"expected two separate foreground processes: {rows!r}")
    results = {}
    for (platform, pid, calls, status, load, elapsed, threads, unknown), minimum in zip(rows, (10, 11)):
        if status != "0" or unknown != "0" or int(calls) < minimum or threads != "1":
            raise AssertionError(f"{platform} failed or skipped file operations: {rows!r}")
        results[platform] = dict(pid=int(pid), calls=int(calls), exit=int(status),
                                 load_ms=int(load), run_ms=int(elapsed))
    if stack_profile:
        stack_results(log, re.finditer(pattern, log), results, stack_profile)
    if pe_bytes is not None:
        # The second file must first be read after the Linux task exits,
        # and the plan must still point to those PE bytes on ring-3 entry.
        demand = list(re.finditer(r"packages: read on demand bytes=(\d+) cluster=(\d+)", log))
        images = list(re.finditer(r"native: (ORBIMG|PE32\+) console bytes=(\d+) regions=(\d+)", log))
        exits = list(re.finditer(pattern, log))
        if (len(demand) != 2 or len(images) != 2
                or demand[0][2] == demand[1][2]
                or images[0][1] != "ORBIMG" or images[0][2] != demand[0][1]
                or images[1][1] != "PE32+" or images[1][2] != demand[1][1]
                or int(demand[1][1]) != pe_bytes or int(images[1][3]) < 1
                or not (demand[0].start() < images[0].start() < exits[0].start()
                        < demand[1].start() < images[1].start() < exits[1].start())):
            raise AssertionError("Win64 did not start directly from its own on-demand PE")
        results["Windows"].update(pe_bytes=pe_bytes, direct=True, regions=int(images[1][3]))
    if second is not None:
        results["boots"] = 2
        results["Windows"]["after_reboot"] = True
    return results


def fail_early(log, platform):
    # A program that already failed cannot produce a missing proof file.
    # Retain its own status instead of replacing it with a sync timeout.
    for status in re.findall(r"native: " + re.escape(platform)
                             + r" ring3 pid=\d+ calls=\d+ exit=(-?\d+)\b", log):
        if int(status) != 0:
            raise AssertionError(f"{platform} process exited with status {status}")


def timestamp_results(results, allocate):
    # Both success lines are checked against files on the guest's own
    # disk. The programs only emit them after checking the time fields.
    if results["Linux"]["calls"] < (19 if allocate else 12) or results["Windows"]["calls"] < 12:
        raise AssertionError("missing timestamp operations")
    results["Linux"]["checked_unix_ns"] = [-1, 1_720_001_234_123_456_789]
    results["Windows"]["checked_filetime"] = [
        116_444_736_000_000_000 + ns // 100 for ns in results["Linux"]["checked_unix_ns"]
    ]


def resize_results(windows, report, length, timestamps):
    # Both a dedicated success line on the guest disk and nine more
    # kernel calls are required. A date-only run also makes extra calls.
    if (not report.endswith(b" resized 8193 and restored\r\n")
            or windows["calls"] < (21 if timestamps else 20)
            or not 0 < length < 8193):
        raise AssertionError("missing Win64 file length checks")
    windows.update(extended_to=8193, restored_to=length, checked_zero_tail=2)


def exercise(qmp, out, root, verifier, *, windows, pe_bytes, search=False, stack_profile=None,
             allocate=False, timestamps=False, win_resize=False, phase=None):
    serial = root / "serial.log"
    reading = phase == "read"
    label = "desktop-files-reboot" if reading else "desktop-files"
    key, _, capture, persisted = actions(qmp, out, root, verifier, label)

    def send(*codes, hold):
        if codes == (";",):
            codes = ("semicolon",)
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    def command(text):
        print(f"running {text}", flush=True)
        gui["type_console_text"](text, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1, timeout=100)

    def verify(name, expected):
        data = persisted(name, expected)
        (out / f"{name}.txt").write_bytes(data)

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    capture("terminal")
    if reading:
        data = (out / "deskseed.txt").read_bytes()
        if not re.fullmatch(rb"[0-9a-f]{16}", data):
            raise AssertionError("missing challenge from the previous boot")
        seed = data.decode("ascii")
        persisted("deskseed", data)
        data = b"linux:" + data
        persisted("linresult", data)
    else:
        seed = secrets.token_hex(8)
        command(f"echo {seed} > deskseed")
        data = seed.encode("ascii")
        verify("deskseed", data)
    inputs = []
    linux_report = b"linux reserved and saved\n" if allocate else b"linux saved\n"
    windows_report = b"windows saved\r\n"
    if timestamps:
        linux_report = (b"linux reserved and verified timestamps\n" if allocate
                        else b"linux verified timestamps\n")
        windows_report = b"windows verified FILETIME\r\n"
    if win_resize:
        windows_report = windows_report.removesuffix(b"\r\n") + b" resized 8193 and restored\r\n"
    for program, tag, prefix, report in [
        ("linhome", "lin", b"linux:", linux_report),
        (windows, "win", b"windows:", windows_report),
    ]:
        if reading and tag == "lin":
            continue
        if search and tag == "win":
            # Only the two names returned by the live directory search
            # identify these files. The binary has no input arguments.
            for letter, src, expected in [("a", "deskseed", seed.encode("ascii")),
                                          ("z", "linresult", data)]:
                name = f"orb{letter}{secrets.token_hex(3)}.pc"
                command(f"cat {src} > {name}")
                verify(name, expected)
                inputs.append(name)
            capture("search-inputs")
            data = seed.encode("ascii") + data
        # Redirection captures only the program's status line. Each result
        # file is created by the program itself, and copied by Orbita's cat.
        command(f"{program} > {tag}report; cat {tag}report; "
                f"cat {tag}result > {tag}copy; cat {tag}copy")
        capture(tag)
        fail_early(serial.read_text(errors="replace"), "Linux" if tag == "lin" else "Windows")
        data = prefix + data
        verify(f"{tag}report", report)
        verify(f"{tag}result", data)
        verify(f"{tag}copy", data)
        if phase == "write":
            return
    first = out / "serial.log" if reading else serial
    second = serial.read_text(errors="replace") if reading else None
    results = check(first.read_text(errors="replace"), pe_bytes, stack_profile, second=second)
    if allocate:
        if results["Linux"]["calls"] < 17:
            raise AssertionError("Linux skipped file allocation or stat checks")
        results["Linux"]["reserved_through"] = 8193
    if timestamps:
        timestamp_results(results, allocate)
    if win_resize:
        resize_results(results["Windows"], (out / "winreport.txt").read_bytes(),
                       len((out / "winresult.txt").read_bytes()), timestamps)
    if search:
        if results["Windows"]["calls"] < 23:
            raise AssertionError("Win64 skipped directory search or file I/O")
        results["Windows"]["search_inputs"] = inputs
    results["Windows"]["source"] = windows
    (out / "desktop-files.json").write_text(json.dumps(results, indent=2) + "\n")
    print("Live home verified with Linux and Win64 foreground commands", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--raw-pe", action="store_true",
                        help="require only the original /pkg/winhome.exe for the Windows step")
    parser.add_argument("--search", action="store_true",
                        help="use a --raw-pe --search disk and verify both discovered files")
    parser.add_argument("--timestamps", action="store_true",
                        help="check signed nanoseconds on Linux and 100 ns FILETIME on the same Win64 inode")
    parser.add_argument("--allocate", action="store_true",
                        help="require --allocate disk, reservation checks and a trimmed result")
    parser.add_argument("--stack-profile", choices=("eager", "demand"),
                        help="check a --stack-probe disk with test-v2-stack-profile or test-v2-stack")
    parser.add_argument("--win-resize", action="store_true",
                        help="require the Win64 resize, zero-fill and truncate probe")
    parser.add_argument("--reboot", action="store_true",
                        help="boot again on the same home disk between Linux and Win64")
    options = parser.parse_args()
    if options.search and options.timestamps:
        parser.error("--timestamps and --search need different Win64 readers")
    if options.search and not options.raw_pe:
        parser.error("--search requires --raw-pe")
    if options.win_resize and (options.search or not options.raw_pe):
        parser.error("--win-resize requires --raw-pe without --search")
    source, pe_bytes = inspect(options.pkg, options.raw_pe)

    def scenario(phase):
        return lambda *ctx: exercise(*ctx, windows=source, pe_bytes=pe_bytes, phase=phase,
                                     search=options.search, stack_profile=options.stack_profile,
                                     allocate=options.allocate, timestamps=options.timestamps,
                                     win_resize=options.win_resize)

    run(options, scenario("write" if options.reboot else None),
        reboot=scenario("read") if options.reboot else None,
        seed=lambda disk: create(disk, 8), cpus=1, memory_mib=1536)
