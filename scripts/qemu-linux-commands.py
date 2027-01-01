#!/usr/bin/env python3
"""Exercise privately linked x86-64 commands through the Orbita desktop.

Input: a boot package disk with /pkg/NAME.orbimg prepared by
orbita-build import-linux. Every case runs as a new foreground process.
The verifier reads actual shell-redirection bytes from a second, disposable
disk. No TAP, forwarding, guest Linux system or account is required.
"""
import json
import re
import subprocess
from pathlib import Path

from gui_fixture import actions, arguments, gui, run

IDENTITY = b'NAME="Orbita OS"\nID=orbita\nPRETTY_NAME="Orbita OS"\n'
# command, literal arguments, exit code, expected stdout, expected stderr
CASES = {
    "hello": ("hello", "", 0, b"Hello, world!\n", 0),
    "dash": ("dash", " -c 'echo $((6*7))'", 0, b"42\n", 0),
    "jq": ("jq", " -n '6*7'", 0, b"42\n", 0),
    "cat": ("cat", " /etc/os-release", 0, IDENTITY, 0),
    "uname": ("uname", " -r", 0, b"6.1.0-orbita\n", 0),
    "printf": ("printf", " '%s' 'native output'", 0, b"native output", 0),
    "mawk": ("mawk", " 'BEGIN {print 6*7}'", 0, b"42\n", 0),
    "xxd": ("xxd", " -p -l 4 /etc/os-release", 0, b"4e414d45\n", 0),
    "cut": ("cut", " -c 1-4 /etc/os-release", 0, b"NAME\nID=o\nPRET\n", 0),
    "ls": ("ls", " -d /etc/os-release", 0, b"/etc/os-release\n", 0),
    "date": ("date", " -u -d @0 +%s", 0, b"0\n", 0),
    "bc": ("bc", " --version", 0, None, 0),
    "streams": ("dash", " -c 'echo bad >&2; echo good; exit 7'", 7, b"good\n", 4),
}
DEFAULT_CASES = list(CASES)
# Additional fixtures. Keep the original PIE-only disk usable.
CASES.update({
    # Every desktop case gets a new file from the shell, never stdin.
    "desktop-files": ("orb-home", " {i}", 0,
                      b"home file verified, cursor shared, append visible, package denied\n", 0),
    "desktop-child": ("orb-home", " {i} child", 0,
                      b"writer SIGSEGV, desktop file and permissions preserved\n", 0),
    "desktop-cat": ("cat", " deskseed{i}", 0, b"fromshell{i}", 0),
    "desktop-gawk": ("gawk", " '{print $1}' deskseed{i}", 0, b"fromshell{i}\n", 0),
    "desktop-dash": ("dash", " -c 'read v < deskseed{i}; echo saved:$v > deskfile{i}; echo written'",
                     0, b"written\n", 0),
    "chromium": ("chromium", " --version", 0, None, 0),
    "yandex": ("yandex_browser", " --version", 0, None, 0),
    "precision": ("orb-fine-clock", "", 0,
                  b"12288 precise clock queries, coarse tick and atomic writes verified\n", 0),
    "wall": ("orb-wall", "", 0, b"32768 wall clock calls verified\n", 0),
    "calls": ("orb-call", "", 0, b"65536 local calls verified\n", 0),
    "spawn": ("orb-spawn", "", 0, b"spawn ENOENT reaped private shared exec verified\n", 0),
    "seccomp": ("orb-policy", "", 0,
                b"seccomp 4096 denials, clock unchanged, fork SIGSYS, parent intact, TRAP ucontext\n", 0),
    "advice": ("orb-advice", "", 0,
               b"DONTFORK hole reused, DOFORK private, parent intact\n"
               b"WIPEONFORK zeroed, KEEPONFORK copied\n"
               b"POPULATE rights checked, pkey_alloc ENOSPC\n", 0),
    "pid-private": ("orb-npid", "", 0,
                    b"private PID scope, no_new_privs inherited, clone and clone3, irreversible drop\n", 0),
    "caps": ("orb-caps", "", 0,
             b"capget, proc and prctl agree, no elevated rights after UID mapping\n", 0),
    "stack-cold": ("orb-stack", " cold", 0,
                   b"stack cold, zero read, direct write, private fork, protection restored\n", 0),
    "stack-eager": ("orb-stack", " eager", 0,
                    b"stack eager, zero read, direct write, private fork, protection restored\n", 0),
    "rusage": ("orb-cpu", "", 0,
               b"rusage cpu sleep excluded, thread, child RSS, WNOWAIT and wait4 agree\n", 0),
    "mremap": ("orb-move", "", 0,
               b"mremap ENOMEM intact, moved, neighbours intact, shrunk, grown, sparse PROT_NONE\n", 0),
    "fd-list": ("orb-list", "", 0,
                b"fd list complete, retained directory detected then closed, no name access\n", 0),
    "fd-root": ("orb-root", "", 0,
                b"fdinfo root isolated, paths denied, owner gone, IPC intact, capabilities empty\n", 0),
    "fdinfo": ("orb-fdi", "", 0,
               b"fdinfo pos flags ino, numeric entries, read-only snapshot after close\n", 0),
    "clone-fs": ("orb-fs", "", 0,
                 b"CLONE_FS cwd and umask, vfork TLS restored, private fds, modes 0640 0600\n", 0),
    "pid-scope": ("orb-pid", "", 0,
                  b"PID namespace init 1, parent 0, inner wait, outer SCM_CREDENTIALS after reap\n", 0),
    "process-family": ("orb-many", "", 0,
                       b"10 live forks, 10 PID scopes, isolated pages, NPROC limit and slot reuse verified\n", 0),
    "wx-policy": ("orb-wx", "", 0,
                  b"NONE RW RX RW, RX write EFAULT, WX RWX EACCES, memfd seal and noexec verified\n", 0),
    "ipc-poll": ("orb-ipc", "", 0,
                 b"ppoll epoll_pwait SIGCHLD wait4 socketpair FIONREAD SCM_RIGHTS SCM_CREDENTIALS verified\n", 0),
    "child-fault": ("orb-child", "", 0,
                    b"wait4 SIGSEGV, exit 139 distinct, parent memory and queue intact\n", 0),
    "proc-status": ("orb-status", "", 0,
                    b"status 37:42 child, 1000:1000 parent, 2 threads, isolated policy, snapshot after join\n", 0),
    "proc-tasks": ("orb-threads", "", 0, b"proc task 1 2 1 links 3 4 3 joined\n", 0),
    "userns": ("orb-userns", "", 0,
               b"userns mapped 37:42 fork exec verified parent 1000:1000 unchanged\n", 0),
    "process-local": ("orb-proc", "", 0, b"truncate and zero regrowth ok\n"
                      b"Unix listener accepted child 42\nSIGCHLD and waitpid status 7\n"
                      b"no_new_privs inherited\nPI futex ownership transferred\n", 0),
    "timer": ("orb-timer", "", 0, b"timerfd absolute periodic dup epoll poll verified\n", 0),
    "gawk": ("gawk", " 'BEGIN {print 6*7}'", 0, b"42\n", 0),
    "gawkfile": ("gawk", " 'END {print NR}' /etc/os-release", 0, b"3\n", 0),
})
# Minimum syscall and direct reply counts. Drive the CLI guard and the
# log assertions from the same set so a new clock case is never skipped.
CLOCK_LIMITS = {"calls": (65542, 62000), "wall": (32770, 31000), "precision": (12289, 11500)}
FIELDS = ("pid", "bytes", "status", "calls", "timers", "enosys", "stdout", "stderr", "elapsed_ms")
ROW = re.compile(
    r"^native: ORBIMG command pid=(\d+) bytes=(\d+) sdk=0 network=offline exit=(-?\d+) "
    r"calls=(\d+) timers=(\d+) enosys=(\d+) stdout=(\d+) stderr=(\d+) elapsed_ms=(\d+)\r?$", re.M)


def child_fault(serial, size):
    """Require one CPL3 write-protection fault while this particular image ran."""
    marker = rf"^packages: read on demand bytes={size} cluster=[1-9][0-9]*\r?$"
    reads = list(re.finditer(marker, serial, re.M))
    if len(reads) != 1:
        raise ValueError("missing unique child-fault image read")
    # Exclude the intentional boot-time fault and faults from earlier calls.
    active = serial[reads[0].end():]
    killed = "Orbita OS: user-mode fault - killing process, kernel continues"
    expected = (r"^Orbita OS FAULT: #PF page fault rip=0x[0-9a-f]+ cr2=0x[0-9a-f]+ "
                r"err=0x7 cs=0x2b rsp=0x[0-9a-f]+\r?\n" + re.escape(killed) + r"\r?$")
    if (active.count("Orbita OS FAULT:") != 1 or active.count(killed) != 1
            or not re.search(expected, active, re.M)):
        raise ValueError("expected one user-mode write to a protected page")


PAGE_KEYS = ("images", "deferred", "populated", "reads", "fetches")
PAGE_FIELDS = "".join(" " + k + r"=([0-9]{1,18})" for k in PAGE_KEYS)


def page_counts(values):
    """Installed bytes include children. Inherited maps may fault independently."""
    counts = dict(zip(PAGE_KEYS, map(int, values)))
    n, delayed, installed, reads, fetches = counts.values()
    if (delayed % 4096 or installed % 4096 or not (2 << 20) * n <= delayed <= (2 << 30) * n
            or (not n and installed) or reads + fetches > installed // 4096):
        raise ValueError("inconsistent command page totals")
    return counts


def acquisition(log, size):
    """Find disk time only when the read and its package id agree exactly."""
    marker = "packages: acquisition "
    if marker not in log:
        return None
    records = re.findall(rf"^packages: acquisition bytes={size} cluster=([1-9][0-9]{{0,9}}) "
                         r"read_us=([0-9]{1,18}) finish_us=([0-9]{1,18})(?: begin_us=([0-9]{1,18}))?\r?\n"
                         rf"packages: read on demand bytes={size} cluster=\1\r?$", log, re.M)
    if log.count(f"{marker}bytes={size} ") != len(records) or len(records) > 1:
        raise ValueError("ambiguous package acquisition")
    if not records:
        return None
    cluster, read, finish = map(int, records[0][:3])
    result = dict(cluster=cluster, read_us=read, finish_us=finish, total_us=read+finish)
    if records[0][3]:
        result["begin_us"] = int(records[0][3])
    prefix = f"packages: pipeline bytes={size} "
    if prefix in log:
        work = re.findall(rf"^{prefix}cluster={cluster} callback_bytes=([0-9]{{1,18}})\r?\n"
                          rf"packages: acquisition bytes={size} cluster={cluster} ", log, re.M)
        if len(work) != 1 or log.count(prefix) != 1 or int(work[0]) >= size or int(work[0]) % 512:
            raise ValueError("inconsistent package verification")
        result["callback_bytes"] = int(work[0])
    return result


def load_metrics(serial, rows):
    """Accept old firmware, but never incomplete, foreign or duplicate telemetry."""
    for key, name, fields in (("mapped", "prepare_us", r" prepare_us=([0-9]{1,18})"),
                              ("finished", "end_us", r" end_us=([0-9]{1,18})"),
                              ("pages", "command_pages", PAGE_FIELDS)):
        marker = f"native: command {key} "
        if marker not in serial:
            continue
        pattern = "^" + re.escape(marker) + r"pid=([1-9][0-9]{0,15})" + fields + r"\r?$"
        samples = re.findall(pattern, serial, re.M)
        if len(samples) != len(rows) or serial.count(marker) != len(rows):
            raise ValueError("incomplete native command load measurements")
        for row, (pid, *values) in zip(rows, samples):
            if int(pid) != row["pid"]:
                raise ValueError("wrong command owner for load measurements")
            if key == "finished":
                row[name] = int(values[0])
            elif key == "mapped":
                micros = int(values[0])
                if micros // 1000 != row.get("prepare_ms"):
                    raise ValueError("command mapping duration mismatch")
                row[name] = micros
            else:
                if "prepare_us" not in row:
                    raise ValueError("missing command mapping duration")
                row[name] = page_counts(values)


def desktop_files(label, i):
    """Expected independent disk reads for this invocation, including repeated cases."""
    if label not in ("desktop-files", "desktop-child", "desktop-cat", "desktop-gawk", "desktop-dash"):
        return {}
    data = f"fromshell{i}".encode("ascii")
    expected = {f"deskseed{i}": data}
    if label in ("desktop-files", "desktop-child", "desktop-dash"):
        expected[f"deskfile{i}"] = expected[f"deskcopy{i}"] = b"saved:" + data + b"\n"
    return expected


def check(serial, completed, sizes, require_local=False, *, disk_files=None):
    """Match output, process status and image size on each completed call."""
    matches = list(ROW.finditer(serial))
    rows = [dict(zip(FIELDS, map(int, m.groups()))) for m in matches]
    if (serial.count("UEFI entry reached") != 1
            or serial.count("native: ORBIMG command ") != len(completed)
            or len(rows) != len(completed) or len({r["pid"] for r in rows}) != len(rows)
            or any(token in serial for token in ("PANIC:", "Exception Type", "kernel fault",
                "unowned frame", "/pkg/elf.orbpkg", "[app] elf:", "desktop: load elf ",
                "native: ORBIMG console ", "app elf exited"))):
        raise ValueError(f"unexpected boot, process path or record count: {rows!r}")
    for i, ((name, data), row) in enumerate(zip(completed, rows)):
        cmd, _, code, expected, err = CASES[name]
        expected_disk = desktop_files(name, i)
        if expected_disk:
            expected = expected.replace(b"{i}", str(i).encode("ascii"))
            if disk_files is None or disk_files.get(i) != expected_disk:
                raise ValueError(f"{name}: missing or incorrect desktop files at invocation {i}")
            row["desktop_files"] = {k: v.decode("ascii") for k, v in expected_disk.items()}
        correct = data == expected
        if name == "bc":
            correct = (re.match(rb"bc \d+\.\d+", data) is not None
                       and b"Free Software Foundation" in data)
        if name == "chromium":
            correct = re.fullmatch(rb"Chromium \d+(?:\.\d+){3}(?: [ -~]*)?\n", data) is not None
        if name == "yandex":
            correct = re.fullmatch(rb"Yandex(?:[ .]Browser)? \d+(?:\.\d+){3}(?: [ -~]*)?\n",
                                   data, re.I) is not None
        if (not correct or row["status"] != code or not row["pid"] or not row["calls"]
                or row["bytes"] != sizes[cmd] or row["stdout"] != len(data)
                or row["stderr"] != err or row["enosys"]):
            raise ValueError(f"{name}: result {data[:160]!r}, record {row!r}")
        row["case"] = name
    for pid, preparation, execution in re.findall(
            r"^linux: command pid=(\d+) prepare_ms=(\d+) run_ms=(\d+)\r?$", serial, re.M):
        pid, preparation, execution = map(int, (pid, preparation, execution))
        row = next((r for r in rows if r["pid"] == pid), None)
        if (not row or "prepare_ms" in row
                or preparation + execution > row["elapsed_ms"]):
            raise ValueError(f"invalid command timings for pid {pid}")
        row.update(prepare_ms=preparation, run_ms=execution)
    if any(r["case"] in ("chromium", "yandex") and "prepare_ms" not in r for r in rows):
        raise ValueError("missing native browser execution timings")
    load_metrics(serial, rows)
    seen = set()
    for pid, count in re.findall(r"^linux: command pid=(\d+) local_calls=(\d+)\r?$", serial, re.M):
        pid, count = int(pid), int(count)
        row = next((r for r in rows if r["pid"] == pid), None)
        if not row or pid in seen or not 0 < count < row["calls"]:
            raise ValueError(f"invalid local reply count for pid {pid}")
        seen.add(pid)
        row["local_calls"] = count
    for i, row in enumerate(rows):
        start = matches[i - 1].end() if i else 0
        load = acquisition(serial[start:matches[i].start()], row["bytes"])
        end = row.pop("end_us", None)
        if load is not None:
            begin = load.pop("begin_us", None)
            if (end is None) != (begin is None):
                raise ValueError("incomplete cold command interval")
            if begin is not None:
                # elapsed_ms uses a millisecond clock with rounded boundaries.
                duration = end - begin
                if not begin or duration < load["total_us"] + max(0, row["elapsed_ms"] - 1) * 1000:
                    raise ValueError("invalid cold command interval")
                row["open_to_exit_us"] = duration
            row["acquisition"] = load
        if row["case"] == "child-fault":
            child_fault(serial[start:matches[i].start()], row["bytes"])
            row["fault"] = "user_write_protection"
        if row["case"] == "seccomp" and row["calls"] - row.get("local_calls", 0) < 4096 + 20:
            raise ValueError(f"missing protected calls on the regular path: {row!r}")
        limits = CLOCK_LIMITS.get(row["case"])
        if limits and (row["calls"] < limits[0] or not row["timers"]
                or (require_local and row.get("local_calls", 0) < limits[1])):
            raise ValueError(f"missing clock calls, timer preemption or direct replies: {row!r}")
    return rows


def fixed_primary(header, name):
    """Check that the program, not a string inside a library, requests the low window."""
    raw_name = name.encode("ascii")
    start = 24 + len(raw_name)
    if (len(header) < start + 64 or int.from_bytes(header[16:20], "little") != len(raw_name)
            or int.from_bytes(header[20:24], "little") < 64 or header[24:start] != raw_name
            or header[start:start+8] != b"ORBIMG\x03\x01"):
        raise ValueError(f"{name}: wrong primary program")
    base = int.from_bytes(header[start+40:start+44], "little")
    entry = int.from_bytes(header[start+8:start+12], "little")
    if not (2 << 20 <= base <= entry < 160 << 20 and base % 4096 == 0):
        raise ValueError(f"{name}: expected an absolute address")
    return base


def inspect(disk, selected):
    entries = subprocess.check_output(["mdir", "-b", "-i", disk, "::/pkg/"], text=True)
    names = {Path(p).name.lower() for p in entries.splitlines()}
    if "elf.orbpkg" in names:
        raise ValueError("the external executable handler is not permitted")
    sizes = {}
    required = {CASES[c][0] for c in selected}
    if {"desktop-files", "desktop-child"}.intersection(selected):
        # The attempted traversal names a real file on the system package disk.
        required.add("hello")
    for command in sorted(required):
        filename = f"{command}.orbimg"
        if filename not in names:
            raise ValueError(f"missing {filename}")
        with subprocess.Popen(["mcopy", "-i", disk, f"::/pkg/{filename}", "-"],
                              stdout=subprocess.PIPE) as stream:
            header = stream.stdout.read(128)
            size = len(header)
            while chunk := stream.stdout.read(65536):
                size += len(chunk)
            if (stream.wait() or len(header) != 128 or header[:8] != b"ORBIMG\x05\x01"
                    or int.from_bytes(header[8:12], "little") != size):
                raise ValueError(f"expected a complete ORBIMG v5 at {filename}")
            if command == "gawk":
                base = fixed_primary(header, command)
                print(f"{command}: fixed image at {base:#x}", flush=True)
            sizes[command] = size
    return sizes


def executable(program, short_names):
    """Avoid builtins and preserve the SDK hello route of `run hello`."""
    if short_names:
        return f"run {program}" if program in ("uname", "cat", "ls") else program
    return f"/pkg/{program}.orbimg"


def exercise(qmp, out, root, verifier, *, selected, sizes, short_names, require_local):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "command")

    def send(*codes, hold):
        more = {"<": ("shift", "comma"), "_": ("shift", "minus"), ";": ("semicolon",), "'": ("apostrophe",), "$": ("shift", "4"),
                "%": ("shift", "5"), "@": ("shift", "2"), "&": ("shift", "7"),
                "{": ("shift", "bracket_left"), "}": ("shift", "bracket_right")}
        if len(codes) == 1:
            ch, = codes
            codes = ("shift", ch.lower()) if ch.isupper() else more.get(ch, codes)
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    capture("terminal")
    completed, disk_files = [], {}
    for i, label in enumerate(selected):
        program, args, _, _, _ = CASES[label]
        dest = f"result{i}"
        files = desktop_files(label, i)
        if files:
            args = args.replace("{i}", str(i))
            seed = f"deskseed{i}"
            gui["type_console_text"](f"echo fromshell{i} > {seed}", send)
            key("ret")
            gui["wait_for_gui_cycles"](serial, 1)
            persisted(seed, files[seed])
        command = f"{executable(program, short_names)}{args} > {dest}; cat {dest}"
        if f"deskfile{i}" in files:
            command += f"; cat deskfile{i} > deskcopy{i}; cat deskcopy{i}"
        print(f"running {label}: {command}", flush=True)
        gui["type_console_text"](command, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1, timeout=240 if label in ("chromium", "yandex") else 100)
        previous = sum(prior == label for prior, _ in completed)
        sample = f"{label}-{previous+1}" if previous else label
        capture(sample)
        data = persisted(dest)
        completed.append((label, data))
        (out / f"{sample}.txt").write_bytes(data)
        if files:
            disk_files[i] = {}
            for name, expected in files.items():
                content = persisted(name, expected)
                (out / f"{sample}-{name}.txt").write_bytes(content)
                disk_files[i][name] = content
        rows = check(serial.read_text(errors="replace"), completed, sizes, require_local, disk_files=disk_files)
        (out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
        print(rows[-1], flush=True)
    print("ORBITA_LINUX_COMMANDS_PASS", len(completed), flush=True)


def parse_args(argv=None):
    parser = arguments(__doc__)
    parser.add_argument("--cases", choices=CASES, nargs="+", default=DEFAULT_CASES)
    parser.add_argument("--short-names", action="store_true", help="Resolve delivered commands by name")
    parser.add_argument("--require-local", action="store_true", help="Require direct replies for clock fixtures")
    options = parser.parse_args(argv)
    if options.require_local and CLOCK_LIMITS.keys().isdisjoint(options.cases):
        parser.error("--require-local needs --cases " + ", ".join(CLOCK_LIMITS))
    return options


if __name__ == "__main__":
    options = parse_args()
    sizes = inspect(options.pkg, options.cases)
    run(options, lambda *ctx: exercise(*ctx, selected=options.cases, sizes=sizes,
                                      short_names=options.short_names, require_local=options.require_local),
        cpus=1, memory_mib=4096 if set(options.cases) & {"chromium", "yandex"} else 1536)
