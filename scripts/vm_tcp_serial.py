"""Exact ordered guest evidence; usable while running and after process stop."""
FAULTS = ("Orbita OS panic", "PANIC:", "Exception Type", "!!! X64 Exception")

MAX_SERIAL_BYTES = 1024 * 1024


def decode_serial(raw, *, stopped=False):
    """Bound input, ignore a live partial line but reject it after stop."""
    if len(raw) > MAX_SERIAL_BYTES:
        raise ValueError("serial log exceeded its bound")
    complete, separator, tail = raw.rpartition(b"\n")
    if stopped and tail.strip():
        raise ValueError("stopped guest left an incomplete serial line")
    if not separator:
        return []
    return [line.strip() for line in complete.decode("utf-8", "replace").split("\n")]


def serial_markers_ready(lines, role, markers):
    """Return false for a valid incomplete prefix; reject any contradiction."""
    exit_prefix = f"Orbita OS: autorun3 vm-tcp-{role} exit="
    ok_exit = exit_prefix + "0 ring3"
    launch_error = f"autorun3 vm-tcp-{role} failed:"
    if any(any(fault in line for fault in (*FAULTS, launch_error)) for line in lines):
        raise ValueError(f"{role}: guest fault or launcher failure")
    if any(line.startswith(exit_prefix) and line != ok_exit for line in lines):
        raise ValueError(f"{role}: unexpected native exit")
    seen = [line for line in lines if line in markers]
    if seen != list(markers[:len(seen)]):
        raise ValueError(f"{role}: repeated or out-of-order marker")
    return len(seen) == len(markers)


def require_completed_serial(lines, role, markers):
    """A stopped guest must have every marker and no trailing bad state."""
    if not serial_markers_ready(lines, role, markers):
        raise ValueError(f"{role}: missing final serial markers")
    other = "client" if role == "server" else "server"
    if any(f"vm-tcp-{other}" in line or "dhcp bound ok" in line or "dhcp discover sent" in line
           for line in lines):
        raise ValueError(f"{role}: unexpected DHCP or other-role execution")
