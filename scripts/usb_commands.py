"""Execute a seven-byte Win64 to Linux pipe in an offline Orbita test kit."""
import re


def _processes(log, count):
    rows = [line for line in log.splitlines() if line.startswith("native: ")]
    if (log.count("UEFI entry reached") != 1 or len(rows) != count
            or any(t in log for t in ("app elf exited", "desktop: load elf", "[app] elf:", "compat offloaded",
                                      "native stderr:", "unowned frame", "Exception Type", "kernel fault", "PANIC:"))):
        raise ValueError("unexpected process path, fallback or restart")
    return rows


def _windows_pid(row):
    match = re.fullmatch(r"native: Windows ring3 pid=([1-9]\d*) calls=[1-9]\d* exit=0 load_ms=\d+ "
                         r"run_ms=\d+ peak_threads=1 unknown=0", row)
    if not match:
        raise ValueError("incorrect Win64 pipe input")
    return int(match[1])


def check_release_commands(log):
    """Release firmware logs only the Windows process and the new GUI window."""
    process, = _processes(log, 1)
    pid = _windows_pid(process)
    opened = [line for line in log.splitlines() if line.startswith("desktop: native window opened calculator ")]
    if len(opened) != 1 or log.index(opened[0]) < log.index(process):
        raise ValueError("expected a single calculator after both byte checks")
    match = re.fullmatch(r"desktop: native window opened calculator pid=([1-9]\d*) mount_ms=\d+", opened[0])
    if not match or int(match[1]) == pid:
        raise ValueError("expected a separate native calculator")
    return {"xxd_win": pid, "calculator": int(match[1])}


def check_commands(log):
    """The final GNU Hello is conditional on the guest byte comparison."""
    rows = _processes(log, 5)
    if not re.fullmatch(r"native: ORBIMG console bytes=[1-9]\d* regions=[1-9]\d*", rows[0]):
        raise ValueError("expected a direct ORBIMG console image")
    if rows[2] != "native: ORBIMG streams stdout=7 stderr=0":
        raise ValueError("incorrect Win64 pipe input")
    pids = [_windows_pid(rows[1])]
    for row, count in zip(rows[3:], (15, 14), strict=True):
        match = re.fullmatch(
            r"native: ORBIMG command pid=(\d+) bytes=[1-9]\d* sdk=0 network=offline exit=0 "
            rf"calls=[1-9]\d* timers=\d+ enosys=0 stdout={count} stderr=0 elapsed_ms=\d+", row)
        if not match:
            raise ValueError("missing cross-ABI comparison or wrong command output")
        pids.append(int(match[1]))
    if len(set(pids)) != 3 or not all(pids):
        raise ValueError("expected three distinct native processes")
    return pids


def commands(q, out, log, gui, *, terminal_open=False, release=False):
    def send(*codes, hold=100):
        if len(codes) == 1:
            codes = {"|": ("shift", "backslash"), ";": ("semicolon",), "=": ("equal",),
                     "$": ("shift", "4"), "&": ("shift", "7")}.get(codes[0], codes)
        q.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
               **{"hold-time": hold})

    if not terminal_open:
        send("esc")
        gui["wait_for_gui_cycles"](log, 2)
        send("ctrl", "alt", "t")
        gui["wait_for_gui_cycles"](log, 2)
    lines = ["echo 00ff4180001782 | /pkg/xxd-win.orbimg -r -p | /pkg/xxd.orbimg -p > hex"]
    if release:
        # No test-kit counters. Require the exact binary round trip before
        # starting Hello, and check all its output bytes including the LF.
        _processes(log.read_text(encoding="utf-8", errors="replace"), 0)
        lines.extend([
            "cat hex; test $(cat hex) = 00ff4180001782 && /pkg/hello.orbimg > reply",
            "cat reply; cat reply | /pkg/xxd.orbimg -p > check",
            "test $(cat check) = " + b"Hello, world!\n".hex() + " && bg calculator",
        ])
    else:
        lines.append("cat hex; test $(cat hex) = 00ff4180001782 && /pkg/hello.orbimg")
    for line in lines:
        if release and line == lines[-1]:
            before = log.read_text(encoding="utf-8", errors="replace")
            if "native window opened calculator " in before:
                raise ValueError("calculator already open before output check")
            q.call("screendump", filename=str(out / "commands-output.ppm"))
        gui["type_console_text"](line, send)
        send("ret")
        gui["wait_for_gui_cycles"](log, 3, timeout=100)
    q.call("screendump", filename=str(out / "commands.ppm"))
    text = log.read_text(encoding="utf-8", errors="replace")
    return check_release_commands(text) if release else check_commands(text)
