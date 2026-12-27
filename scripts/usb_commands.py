"""Execute a seven-byte Win64 to Linux pipe in an offline Orbita test kit."""
import re


def check_commands(log):
    """The final GNU Hello is conditional on the guest byte comparison."""
    rows = [line for line in log.splitlines() if line.startswith("native: ")]
    if (log.count("UEFI entry reached") != 1 or len(rows) != 5
            or any(t in log for t in ("app elf exited", "desktop: load elf", "[app] elf:", "compat offloaded",
                                      "native stderr:", "unowned frame", "Exception Type", "kernel fault", "PANIC:"))):
        raise ValueError("unexpected process path, fallback or restart")
    if not re.fullmatch(r"native: ORBIMG console bytes=[1-9]\d* regions=[1-9]\d*", rows[0]):
        raise ValueError("expected a direct ORBIMG console image")
    windows = re.fullmatch(r"native: Windows ring3 pid=(\d+) calls=[1-9]\d* exit=0 load_ms=\d+ "
                           r"run_ms=\d+ peak_threads=1 unknown=0", rows[1])
    if not windows or rows[2] != "native: ORBIMG streams stdout=7 stderr=0":
        raise ValueError("incorrect Win64 pipe input")
    pids = [int(windows[1])]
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


def commands(q, out, log, gui, *, terminal_open=False):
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
    for line in [
        "echo 00ff4180001782 | /pkg/xxd-win.orbimg -r -p | /pkg/xxd.orbimg -p > hex",
        "cat hex; test $(cat hex) = 00ff4180001782 && /pkg/hello.orbimg",
    ]:
        gui["type_console_text"](line, send)
        send("ret")
        gui["wait_for_gui_cycles"](log, 3, timeout=100)
    q.call("screendump", filename=str(out / "commands.ppm"))
    return check_commands(log.read_text(encoding="utf-8", errors="replace"))
