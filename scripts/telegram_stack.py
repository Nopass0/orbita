"""Tie the initial stack mapping to the exact cold Telegram boot and teardown."""
import re


def initial_pages(log, guest, cpus, enabled, mapped_ms):
    """Only accept the ordinary offline reader and a single ordered launch."""
    if any(marker in log for marker in ("PANIC:", "Exception Type", "linux: Telegram demand ",
                                        "linux: Telegram primary ", "linux: Telegram sparse tlb ")):
        raise ValueError("unexpected reader, fault or other policy in stack comparison")
    position = 0

    def require(prefix, suffix=""):
        nonlocal position
        line = re.search(rf"^{re.escape(prefix)}{suffix}$", log, re.M)
        if not line or line.start() < position or log.count(prefix) != 1:
            raise ValueError(f"missing, duplicate or out-of-order stack marker: {prefix}")
        position = line.end()
        return line

    require("Orbita OS: UEFI entry reached")
    require("Orbita OS: smp AP bring-up ", f"started_cpus={cpus} firmware_aps={cpus-1}")
    if (type(guest.get("files")) is not int or guest["files"] < 1
            or any(type(row.get("clients")) is not int or row["clients"] < 1
                   or type(row.get("releases")) is not int for row in (guest, guest["stop"]))):
        raise ValueError("invalid full profile or client count")
    require("linux: verified profile=telegram ", f"files={guest['files']} mount_ms={guest['mount_ms']}")
    require("linux: Telegram waiting for first window")
    marker = require("linux: Telegram initial stack ", r"committed=([1-9][0-9]*) pending=(0|[1-9][0-9]*) guards=2")
    pages = tuple(map(int, marker.groups()))
    if pages != ((16, 2032) if enabled else (2048, 0)):
        raise ValueError("wrong initial stack mapping for this arm")
    require("linux: Telegram mapped private root ", f"sdk=0 network=offline elapsed_ms={mapped_ms}")
    for phase in ("first", "stop"):
        info = guest if phase == "first" else guest["stop"]
        elapsed = info["first_frame_ms" if phase == "first" else "elapsed_ms"]
        require(f"linux: Telegram {phase} elapsed_ms=",
                rf"{elapsed} calls={info['calls']} timers={info['timers']} enosys=0 "
                rf"clients={info['clients']} protocol_errors=0 frames={info['frames']} "
                rf"releases={info['releases']} notices=[0-9]+ last=none")
    require("desktop job telegram exit=", r"0 slices=[1-9][0-9]*(?: .*)?")
    return dict(guest_initial_stack_pages=pages[0], guest_pending_stack_pages=pages[1],
                guest_initial_stack_bytes=pages[0] * 4096)
