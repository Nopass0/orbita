#!/usr/bin/env python3
"""Prove live shell, static Linux and Win64 file exchange on Orbita.

Build the package disk with scripts/fixtures/desktop-files/build.py. A fresh
challenge is not known to either application at build time. Neither program
receives it as an argument or via stdin. Capture the terminal after each
native invocation, and open the independent home disk to verify every file.
With --reboot a second instance boots with clean firmware and the same
home disk. With --win-info the independent Linux reader runs after reboot.
With --win-tree the PE removes a persisted Linux file and its directory
before the Linux reader verifies the new directory tree. Without --win-info
only the Linux writer runs in the first boot of a --reboot test.
With --win-paths the PE writes an absolute UTF-8 path, reads the same
file by its relative UTF-16 name and can share it with the Linux reader.
With --win-args pass the fresh challenge, a quoted pair and an empty word
to the file-only control or a program with the chosen import route.
The tabs route also reads a tab-separated word written by the Linux program.
"""
import json
import re
import secrets
import subprocess
import time

from gui_fixture import actions, arguments, gui, run
from orbita_disk import create


def inspect(disk, raw_pe=False):
    source, size, _ = inspect_packages(disk, raw_pe, False)
    return source, size


def inspect_packages(disk, raw_pe, win_info):
    if disk.stat().st_size != 4 * 1024 * 1024:
        raise ValueError("use the dedicated desktop-files package disk")
    windows = "winhome.exe" if raw_pe else "winhome.orbimg"
    listing = subprocess.check_output(["mdir", "-b", "-i", disk, "::/pkg/"],
                                      text=True, timeout=10).splitlines()
    programs = [("linhome.orbimg", 1), (windows, 3)]
    if win_info:
        programs.append(("lincheck.orbimg", 1))
    if sorted(listing) != sorted(f"::/pkg/{name}" for name, _ in programs):
        raise ValueError(f"unexpected package contents {listing!r}")
    lengths = {}
    for name, kind in programs:
        data = subprocess.check_output(["mcopy", "-i", disk, f"::/pkg/{name}", "-"], timeout=10)
        if name.endswith(".exe"):
            offset = int.from_bytes(data[60:64], "little")
            header = data[offset:offset + 96]
            if (data[:2] != b"MZ" or header[:6] != b"PE\0\0\x64\x86"
                    or header[24:26] != b"\x0b\x02" or header[92:94] != b"\x03\0"):
                raise ValueError("expected an x86-64 PE32+ console executable")
        elif data[:12] != b"ORBIMG\x02\x01" + kind.to_bytes(4, "little"):
            raise ValueError(f"unexpected console image: {name}")
        lengths[name] = len(data)
    return f"/pkg/{windows}", lengths.get("winhome.exe"), lengths.get("lincheck.orbimg")


STACK_MODES = ("eager", "demand", "plain-eager", "plain-demand")


def stack_results(log, exits, results, mode):
    pattern = (r"v2-stack: pid=(\d+) initial_bytes=(\d+) committed_bytes=(\d+) "
               r"faults=(\d+) install_us=(\d+) setup_us=(\d+)")
    reports = list(re.finditer(pattern, log))
    plain = mode in ("plain-eager", "plain-demand")
    expected = [("Linux", 13, 10 if plain else 16), ("Windows", 6, 11)]
    if "LinuxReader" in results:
        expected.append(("LinuxReader", 3, 9))
    if (mode not in STACK_MODES or len(reports) != len(expected)
            or log.count("v2-stack:") != len(expected)):
        raise AssertionError("expected one measured x64 stack per process")
    lower = 0
    # Plain binaries use only the top group. Probe binaries also perform
    # two user touches and disjoint kernel reads, writable checks and copyouts.
    # No user fault may hide a missing copyout.
    for report, end, (name, groups, minimum) in zip(reports, exits, expected):
        row = results[name]
        pid, initial, committed, faults, install, setup = map(int, report.groups())
        actual = (initial, committed, faults)
        if mode == "demand":
            sizes = (32768, groups * 32768, 2)
        elif mode == "plain-demand":
            sizes = (32768, 32768, 0)
        else:
            sizes = (2 << 20, 2 << 20, 0)
        if (not lower <= report.start() < end.start() or pid != row["pid"]
                or row["calls"] < minimum or actual != sizes or install > setup):
            raise AssertionError(f"{end[1]} {mode} stack mismatch: {report[0]}, {row!r}")
        row.update(initial_bytes=initial, committed_bytes=committed, faults=faults,
                   install_us=install, setup_us=setup)
        lower = end.end()


def check(log, pe_bytes=None, stack_profile=None, *, second=None, reader_bytes=None):
    errors = ["PANIC:", "Exception Type", "paging: rejected unowned frame",
              "native: Windows rejected service=", "native: unsupported syscall"]
    boots = [log] if second is None else [log, second]
    for boot in boots:
        if boot.count("UEFI entry reached") != 1 or any(s in boot for s in errors):
            raise AssertionError("expected one clean Orbita boot per log")
    pattern = (r"native: (Linux|Windows) ring3 pid=(\d+) calls=(\d+) exit=(-?\d+) "
               r"load_ms=(\d+) run_ms=(\d+) peak_threads=(\d+) unknown=(\d+)")
    programs = [("Linux", "Linux", 10), ("Windows", "Windows", 11)]
    if reader_bytes is not None:
        if pe_bytes is None:
            raise AssertionError("the return trip requires an original PE")
        programs.append(("LinuxReader", "Linux", 9))
    # Only the last command runs after reboot. A PID can be reused across
    # boots, but not for two different commands in the same session.
    groups = [programs] if second is None else [programs[:-1], programs[-1:]]
    results = {}
    for boot, group in zip(boots, groups):
        matches = list(re.finditer(pattern, boot))
        if ([m[1] for m in matches] != [p[1] for p in group]
                or len({m[2] for m in matches}) != len(group)
                or matches[0].start() < boot.index("UEFI entry reached")):
            raise AssertionError(f"expected separate foreground commands {group!r}")
        if pe_bytes is not None and (boot.count("packages: read on demand") != len(group)
                                     or boot.count(" console bytes=") != len(group)):
            raise AssertionError("expected one program read and mapping per process")
        if stack_profile and boot.count("v2-stack:") != len(group):
            raise AssertionError("expected one stack report per process")
        for row, (name, _, minimum) in zip(matches, group):
            _, pid, calls, status, load, elapsed, threads, unknown = row.groups()
            if status != "0" or unknown != "0" or int(calls) < minimum or threads != "1":
                raise AssertionError(f"{name} failed or skipped file operations: {row[0]}")
            results[name] = dict(pid=int(pid), calls=int(calls), exit=int(status),
                                 load_ms=int(load), run_ms=int(elapsed))
    log = "\n".join(boots)
    if stack_profile:
        stack_results(log, re.finditer(pattern, log), results, stack_profile)
    if pe_bytes is not None:
        # Each command must first be read after its predecessor exits.
        demand = list(re.finditer(r"packages: read on demand bytes=(\d+) cluster=(\d+)", log))
        images = list(re.finditer(r"native: (ORBIMG|PE32\+) console bytes=(\d+) regions=(\d+)", log))
        exits = list(re.finditer(pattern, log))
        if (len(demand) != len(programs) or len(images) != len(programs)
                or len({int(d[2]) for d in demand}) != len(programs)):
            raise AssertionError("expected one distinct on-demand image per command")
        lower = 0
        for read, image, end, (name, platform, _) in zip(demand, images, exits, programs):
            kind = "PE32+" if platform == "Windows" else "ORBIMG"
            if (image[1] != kind or image[2] != read[1] or int(image[3]) < 1
                    or not lower <= read.start() < image.start() < end.start()):
                raise AssertionError(f"{name} did not use its own on-demand image")
            lower = end.end()
        if int(demand[1][1]) != pe_bytes:
            raise AssertionError("expected the original on-demand PE size")
        if reader_bytes is not None and int(demand[2][1]) != reader_bytes:
            raise AssertionError("expected the independent Linux reader")
        results["Windows"].update(pe_bytes=pe_bytes, direct=True, regions=int(images[1][3]))
    if second is not None:
        results["boots"] = 2
        results[programs[-1][0]]["after_reboot"] = True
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


OFFSET_REPORT = b" offsets 4294967297"
PATH_REPORT = b" UTF-8 cwd"
MODULE_REPORT = b" module A W"
FIND_REPORT = b" find A 2"
MIXED_REPORT = b" cursor A W"
PATH_FILE = "тест/файл.txt"
ARGUMENTS = {
    "files": (b"", []),
    "narrow": (b" line A", ["GetCommandLineA"]),
    "wide": (b" line W", ["GetCommandLineW"]),
    "argv": (b" argv 4", ["GetCommandLineW", "CommandLineToArgvW"]),
    "both": (b" lines A W", ["GetCommandLineA", "GetCommandLineW"]),
    "tabs": (b" tab A W 5", ["GetCommandLineA", "GetCommandLineW", "CommandLineToArgvW"]),
}


def argument_command(program, seed, route=None):
    if not re.fullmatch(r"[0-9a-f]{16}", seed):
        raise ValueError("expected a fresh terminal challenge")
    # Tab is completion in the terminal. The inner cat supplies a literal
    # tab inside a single quoted argument without changing keyboard handling.
    extra = ' "$(cat lintab)"' if route == "tabs" else ""
    return f'{program} {seed} "two words"{extra} ""'


def path_marker(route, module, find):
    arguments = ARGUMENTS[route][0] if route else b""
    marker = PATH_REPORT + arguments + (MODULE_REPORT if module else b"")
    marker += FIND_REPORT if find else b""
    return marker + (MIXED_REPORT if find == "mixed" else b"")


def file_call_minimum(timestamps, resize, info, tree):
    baseline = 55 if tree else 27 if info else 12 if timestamps else 11
    return baseline + (9 if resize else 0)


def path_results(results, seed, saved, report, *, timestamps, resize, tree, offsets,
                 args=None, module=False, find=False):
    # Count both current-directory encodings, two pointer checks, a failed
    # change, an absolute write, a relative read and the return to C:\.
    win = results["Windows"]
    reader = results.get("LinuxReader")
    base = file_call_minimum(timestamps, resize, reader is not None, tree)
    imports = ARGUMENTS[args][1] if args else []
    minimum = base + 19 + (13 if offsets else 0) + len(imports)
    # Both names at launch and again in the new directory, followed by
    # two short buffers and their separate GetLastError checks.
    if module:
        minimum += 8
    # Create, write, close and remove a second file. Five calls for the
    # two-name search, four for the filtered search and three for ReadFile.
    if find:
        minimum += 16
    if find == "mixed":
        # Start, get the other entry, exhaust, query the error and close.
        minimum += 2 * 5
    if (not win.get("direct") or win["calls"] < minimum or report.count(PATH_REPORT) != 1
            or path_marker(args, module, find) not in report
            or report.count(FIND_REPORT) != int(bool(find))
            or report.count(MIXED_REPORT) != int(find == "mixed")
            or report.count(MODULE_REPORT) != int(module)
            or any(report.count(mark) != int(mode == args)
                   for mode, (mark, _) in ARGUMENTS.items() if mark)
            or not re.fullmatch(rb"[0-9a-f]{16}", seed) or saved != seed
            or (reader is not None and reader["calls"] < (17 if tree else 12))):
        raise AssertionError("missing UTF-8 path operations or incorrect relative read")
    if module:
        win.update(module_file=r"C:\winhome.exe", module_imports=["GetModuleFileNameA", "GetModuleFileNameW"])
    if find:
        win.update(utf8_search_names=["файл.txt", "файл2.txt"], find_record_bytes=320)
    if find == "mixed":
        win.update(find_wide_record_bytes=592, find_cursor_order=["A-W-A", "W-A-W"])
    if args:
        words = [seed.decode("ascii"), "two words"]
        if args == "tabs":
            words.append("two\twords")
        win.update(argument_imports=imports, sent_arguments=words + [""], checked_arguments=bool(imports))
    win.update(current_directory="C:\\тест", utf8_leaf_offset=12, utf16_leaf_offset_bytes=16)
    for row in (win, reader):
        if row is not None:
            row.update(shared_file=f"/home/user/{PATH_FILE}", shared_bytes=len(saved))


def offset_results(windows, report, length, *, timestamps, resize, info, tree):
    # The PE checks the ambiguous sentinel, the high-word carry, its Ex
    # cursor and a byte from the fresh challenge. These are 13 extra calls.
    minimum = file_call_minimum(timestamps, resize, info, tree) + 13
    suffix = OFFSET_REPORT + (b" resized 8193 and restored" if resize else b"") + b"\r\n"
    if (not windows.get("direct") or windows["calls"] < minimum
            or not report.endswith(suffix) or report.count(OFFSET_REPORT) != 1
            or length != len(b"windows:linux:") + 16):
        raise AssertionError("missing split Win64 seeks or changed file length")
    windows.update(split_position=(1 << 32) + 1, unchanged_length=length,
                   checked_last_byte=True)


def resize_results(windows, report, length, timestamps):
    # Both a dedicated success line on the guest disk and nine more
    # kernel calls are required. A date-only run also makes extra calls.
    if (not report.endswith(b" resized 8193 and restored\r\n")
            or windows["calls"] < (21 if timestamps else 20)
            or not 0 < length < 8193):
        raise AssertionError("missing Win64 file length checks")
    windows.update(extended_to=8193, restored_to=length, checked_zero_tail=2)


def tree_ready(listing):
    home = listing["/home/user"].split(b"\0")
    return (not home[-1] and b"prior" not in home and home.count(b"tree") == 1
            and listing["/home/user/tree"] == b"kept\0"
            and listing["/home/user/tree/kept"] == b"receipt\0")


def synced_tree(verifier, disk):
    # File contents and the removal of older names may reach disk in
    # different frames. Never reboot based on the new receipt alone.
    until = time.monotonic() + 35
    while time.monotonic() < until:
        listing = {}
        for name in ("/home/user", "/home/user/tree", "/home/user/tree/kept"):
            result = subprocess.run([verifier, "list", disk, name], capture_output=True, timeout=5)
            if result.returncode:
                break
            listing[name] = result.stdout
        else:
            if tree_ready(listing):
                return listing
        time.sleep(0.25)
    raise AssertionError("missing native tree sync or stale home entries")


def tree_results(results, seed, cache, receipt, listing, resize, allocate):
    # Four Linux calls create and populate the old directory on disk.
    # The PE makes 28 more calls including failing operations and their
    # GetLastError checks. The reader requires two ENOENTs and a fresh read.
    if (not re.fullmatch(rb"[0-9a-f]{16}", seed) or cache != seed or receipt != seed[::-1]
            or not tree_ready(listing)
            or results["Linux"]["calls"] < (23 if allocate else 16)
            or results["Windows"]["calls"] < (64 if resize else 55)
            or results["LinuxReader"]["calls"] < 14):
        raise AssertionError("missing tree operations, stale names or incorrect receipt")
    results["Linux"]["created"] = "/home/user/prior/cache"
    for name in ("Windows", "LinuxReader"):
        results[name].update(receipt="/home/user/tree/kept/receipt", receipt_bytes=len(receipt),
                             removed_directories=["/home/user/prior", "/home/user/tree/stage"])


def info_results(results, win_report, linux_report, resize, tree=False, offsets=False,
                 paths=False, args=None, module=False, find=False):
    # The two applications independently encode the allocated byte count
    # and metadata change time. Compare all bits, including after a reboot.
    suffix = path_marker(args, module, find) if paths else b""
    suffix += OFFSET_REPORT if offsets else b""
    suffix += b" resized 8193 and restored" if resize else b""
    win_tree = rb"windows verified tree cleanup\r\n" if tree else b""
    linux_tree = b"linux verified tree receipt and cleanup\n" if tree else b""
    if paths:
        linux_tree += b"linux verified UTF-8 file\n"
    match = re.fullmatch(rb"([0-9a-f]{16}) ([0-9a-f]{16})\n" + win_tree
                         + rb"windows verified FILETIME basic and standard" + suffix + rb"\r\n",
                         win_report)
    if (not match or linux_report != win_report[:34] + linux_tree + b"linux verified Win64 dates and size\n"
            or results["Windows"]["calls"] < (36 if resize else 27)
            or results["LinuxReader"]["calls"] < 9):
        raise AssertionError(f"file information checks failed: {win_report!r}, {linux_report!r}")
    allocation, changed = (int(value, 16) for value in match.groups())
    if allocation < 512 or allocation % 512 or not changed:
        raise AssertionError("missing allocation or change time")
    for name in ("Windows", "LinuxReader"):
        results[name].update(allocation_bytes=allocation, change_filetime=changed)


def exercise(qmp, out, root, verifier, *, windows, pe_bytes, search=False, stack_profile=None,
             allocate=False, timestamps=False, win_resize=False, win_tree=False,
             phase=None, reader_bytes=None, win_offsets=False, win_paths=False, win_args=None,
             win_module=False, win_find=False):
    serial = root / "serial.log"
    reading = phase == "read"
    win_info = reader_bytes is not None
    label = "desktop-files-reboot" if reading else "desktop-files"
    key, _, capture, persisted = actions(qmp, out, root, verifier, label)

    def send(*codes, hold):
        if codes == (";",):
            codes = ("semicolon",)
        elif codes == ("$",):
            codes = ("shift", "4")
        elif codes == ('"',):
            codes = ("shift", "apostrophe")
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    def command(text):
        print(f"running {text}", flush=True)
        gui["type_console_text"](text, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1, timeout=100)

    def verify(name, expected, *, output=None):
        data = persisted(name, expected)
        (out / f"{output or name}.txt").write_bytes(data)

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    capture("terminal")
    if reading:
        data = (out / "deskseed.txt").read_bytes()
        if not re.fullmatch(rb"[0-9a-f]{16}", data):
            raise AssertionError("missing challenge from the previous boot")
        seed = data.decode("ascii")
        persisted("deskseed", data)
        if win_args == "tabs":
            persisted("lintab", b"two\twords")
        data = b"linux:" + data
        persisted("linresult", data)
        if win_info:
            persisted("winresult", b"windows:" + data)
            persisted("winreport", (out / "winreport.txt").read_bytes())
            if win_tree:
                persisted("tree/kept/receipt", seed.encode("ascii")[::-1])
            if win_paths:
                persisted(PATH_FILE, seed.encode("ascii"))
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
    if win_paths:
        windows_report = windows_report.removesuffix(b"\r\n") + path_marker(win_args, win_module, win_find) + b"\r\n"
    if win_offsets:
        windows_report = windows_report.removesuffix(b"\r\n") + OFFSET_REPORT + b"\r\n"
    if win_resize:
        windows_report = windows_report.removesuffix(b"\r\n") + b" resized 8193 and restored\r\n"
    for program, tag, prefix, report in [
        ("linhome", "lin", b"linux:", linux_report),
        (windows, "win", b"windows:", windows_report),
    ]:
        if reading and (tag == "lin" or win_info):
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
        if win_args and tag == "win":
            program = argument_command(program, seed, win_args)
        command(f"{program} > {tag}report; cat {tag}report; "
                f"cat {tag}result > {tag}copy; cat {tag}copy")
        capture(tag)
        fail_early(serial.read_text(errors="replace"), "Linux" if tag == "lin" else "Windows")
        data = prefix + data
        verify(f"{tag}result", data)
        verify(f"{tag}copy", data)
        verify(f"{tag}report", None if win_info and tag == "win" else report)
        if win_args == "tabs" and tag == "lin":
            verify("lintab", b"two\twords")
        if win_tree:
            if tag == "lin":
                verify("prior/cache", seed.encode("ascii"), output="prior-cache")
            else:
                verify("tree/kept/receipt", seed.encode("ascii")[::-1], output="receipt")
        if win_paths and tag == "win":
            verify(PATH_FILE, seed.encode("ascii"), output="path-proof")
        if phase == "write" and (not win_info or tag == "win"):
            if win_tree:
                synced_tree(verifier, root / "disk.img")
            return
    if win_info:
        command("lincheck > checkreport; cat checkreport")
        capture("check")
        fail_early(serial.read_text(errors="replace"), "Linux")
        verify("checkreport", None)
    first = out / "serial.log" if reading else serial
    second = serial.read_text(errors="replace") if reading else None
    results = check(first.read_text(errors="replace"), pe_bytes, stack_profile,
                    second=second, reader_bytes=reader_bytes)
    if allocate:
        if results["Linux"]["calls"] < 17:
            raise AssertionError("Linux skipped file allocation or stat checks")
        results["Linux"]["reserved_through"] = 8193
    if timestamps:
        timestamp_results(results, allocate)
    if win_offsets:
        offset_results(results["Windows"], (out / "winreport.txt").read_bytes(),
                       len((out / "winresult.txt").read_bytes()), timestamps=timestamps,
                       resize=win_resize, info=win_info, tree=win_tree)
    if win_resize:
        resize_results(results["Windows"], (out / "winreport.txt").read_bytes(),
                       len((out / "winresult.txt").read_bytes()), timestamps)
    if win_info:
        info_results(results, (out / "winreport.txt").read_bytes(),
                     (out / "checkreport.txt").read_bytes(), win_resize, win_tree, win_offsets,
                     win_paths, win_args, win_module, win_find)
    if win_paths:
        path_results(results, seed.encode("ascii"), (out / "path-proof.txt").read_bytes(),
                     (out / "winreport.txt").read_bytes(), timestamps=timestamps,
                     resize=win_resize, tree=win_tree, offsets=win_offsets, args=win_args,
                     module=win_module, find=win_find)
    if win_tree:
        listing = synced_tree(verifier, root / "disk.img")
        tree_results(results, seed.encode("ascii"), (out / "prior-cache.txt").read_bytes(),
                     (out / "receipt.txt").read_bytes(), listing, win_resize, allocate)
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
    parser.add_argument("--stack-profile", choices=STACK_MODES,
                        help="check test-v2-stack-profile or test-v2-stack, use plain-* without --stack-probe")
    parser.add_argument("--win-info", action="store_true",
                        help="compare Win64 file information with a final Linux fstat")
    parser.add_argument("--win-tree", action="store_true",
                        help="verify Win64 directory creation and cleanup from Linux, requires --win-info")
    parser.add_argument("--win-args", choices=tuple(ARGUMENTS),
                        help="pass fresh, quoted and empty arguments on a matching --win-paths disk")
    parser.add_argument("--win-find", nargs="?", const="utf8", choices=("utf8", "mixed"),
                        help="verify two names and optionally switch A/W on the same search cursor")
    parser.add_argument("--win-module", action="store_true",
                        help="check both module name imports with --win-paths")
    parser.add_argument("--win-paths", action="store_true",
                        help="check UTF-8 and UTF-16 paths from the original PE on the home disk")
    parser.add_argument("--win-offsets", action="store_true",
                        help="require split size and seek checks on the original PE")
    parser.add_argument("--win-resize", action="store_true",
                        help="require the Win64 resize, zero-fill and truncate probe")
    parser.add_argument("--reboot", action="store_true",
                        help="boot again on the same home disk before the last program")
    options = parser.parse_args()
    if options.search and options.timestamps:
        parser.error("--timestamps and --search need different Win64 readers")
    if options.search and not options.raw_pe:
        parser.error("--search requires --raw-pe")
    if options.win_find and not options.win_paths:
        parser.error("--win-find requires --win-paths")
    if options.win_module and not options.win_paths:
        parser.error("--win-module requires --win-paths")
    if options.win_args and not options.win_paths:
        parser.error("--win-args requires --win-paths")
    if options.win_paths and (options.search or not options.raw_pe):
        parser.error("--win-paths requires --raw-pe without --search")
    if options.win_offsets and (options.search or not options.raw_pe):
        parser.error("--win-offsets requires --raw-pe without --search")
    if options.win_resize and (options.search or not options.raw_pe):
        parser.error("--win-resize requires --raw-pe without --search")
    if options.win_tree and not options.win_info:
        parser.error("--win-tree requires --win-info")
    if options.win_info and not (options.raw_pe and options.timestamps):
        parser.error("--win-info requires --raw-pe and --timestamps")
    source, pe_bytes, reader_bytes = inspect_packages(options.pkg, options.raw_pe, options.win_info)

    def scenario(phase):
        return lambda *ctx: exercise(*ctx, windows=source, pe_bytes=pe_bytes, phase=phase,
                                     search=options.search, stack_profile=options.stack_profile,
                                     allocate=options.allocate, timestamps=options.timestamps,
                                     win_resize=options.win_resize, win_tree=options.win_tree,
                                     reader_bytes=reader_bytes, win_offsets=options.win_offsets,
                                     win_paths=options.win_paths, win_args=options.win_args,
                                     win_module=options.win_module, win_find=options.win_find)

    run(options, scenario("write" if options.reboot else None),
        reboot=scenario("read") if options.reboot else None,
        seed=lambda disk: create(disk, 8), cpus=1, memory_mib=1536)
