"""Manual, account-free network observation of the verified original client.

Only the public welcome screen is used. The client is closed without starting
sign-in. Raw screens, the disk and the serial log stay in a temporary directory.
Only a small schema of numeric counters is eligible for publication.
"""
from functools import partial
import hashlib
import json
from pathlib import Path
import re
import tempfile
import time

import desktop_files_tcp as files
import desktop_usb
import gui_fixture
import telegram_short_view as view

TAG = "usb-tcp:"
FIELDS = ("started", "connected", "sent", "received", "denied")
FINAL = re.compile(TAG + r" closed pid=([1-9]\d{0,9})" + "".join(
    rf" {key}=(0|[1-9]\d{{0,19}})" for key in FIELDS), re.ASCII)
OBSERVE_SECONDS = 25


def receipt(before, opened, closed, pid):
    """Require one clean boot, one verified foreground owner and its final totals."""
    files.USB["cold"](before)
    if TAG in opened or not closed.startswith(opened) or files.owner(before, opened, None) != pid:
        raise ValueError("wrong network owner")
    files.check_boot(closed, pid)
    tail = closed[len(opened):]
    if (tail.count(TAG) != 1 or files.LOAD in tail or files.WINDOW in tail
            or tail.index(TAG) > tail.index(files.EXIT)):
        raise ValueError("missing or displaced network receipt")
    line = next(s for s in tail.splitlines() if TAG in s)
    return counters(line, pid)


def counters(line, pid):
    """Accept only the kernel's complete, bounded per-owner close receipt."""
    match = FINAL.fullmatch(line)
    if not match or int(match[1]) != pid:
        raise ValueError("unexpected network receipt")
    result = dict(zip(FIELDS, map(int, match.groups()[1:]), strict=True))
    if (max(result.values()) >= 1 << 64 or result["connected"] > result["started"]
            or not result["started"] and (result["sent"] or result["received"])):
        raise ValueError("impossible network counters")
    return result


def observed(totals):
    # Bytes here are counted at the actual guest stream read, excluding
    # retransmissions and MSG_PEEK. They cannot prove protocol login.
    return all(totals[k] > 0 for k in ("connected", "sent", "received"))


def exercise(qmp, out, root, verifier, *, result):
    serial = root / "serial.log"

    def log():
        return serial.read_text(errors="replace")

    key, _, capture, _ = gui_fixture.actions(qmp, out, root, verifier, "desktop")
    _, target = files.USB["select"](qmp, serial, key, capture)
    files.consent(qmp, target, key, capture, True)
    before = log()
    files.USB["cold"](before)
    if TAG in before:
        raise ValueError("network report before authorization")
    prior_bytes = files.CLIENT["media_stats"](qmp)
    start = time.monotonic_ns()
    key("ret")

    def current():
        text = log()
        files.check_boot(text, None)
        if not text.startswith(before) or TAG in text:
            raise ValueError("session changed while observing welcome")
        return text

    def welcome(frame):
        button = files.tg.welcome_button(frame)
        box = view.surface(frame, button)
        return box if box and not view.navigation(frame, box) else None

    _, _, bounds = files.stable(capture, out, "welcome", welcome, current, start)
    pid = files.owner(before, current(), None)
    # Do not press Start Messaging or interact with account controls.
    deadline = time.monotonic() + OBSERVE_SECONDS
    while time.monotonic() < deadline:
        current()
        time.sleep(.2)
    opened = current()
    key("alt", "f4")
    deadline = time.monotonic() + 30
    while files.EXIT not in log():
        if time.monotonic() > deadline:
            raise TimeoutError("original client did not close")
        time.sleep(.1)
    files.gui["wait_for_gui_cycles"](serial, 3)
    counters = receipt(before, opened, log(), pid)
    count = files.CLIENT["media_stats"](qmp) - prior_bytes
    if count < files.CLIENT["PROGRAM"][0]:
        raise ValueError("incomplete protected media transfer")
    volume = desktop_usb.partition(root / "packages.img")
    files.CLIENT["check_media"](volume, indexed=False)
    files.BUILD["require_archive_only"](volume)
    result.update(approval_count=1, welcome=True, started_sign_in=False, exit=0, device_writes=0,
                  read_bytes=count, welcome_upper_ns=bounds["upper_ns"],
                  observation_seconds=OBSERVE_SECONDS, tcp=counters, bidirectional=observed(counters))


def main():
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--program", required=True, type=Path)
    parser.add_argument("--system", required=True, type=Path)
    parser.add_argument("--public-telegram", action="store_true",
                        help="let the pinned Telegram contact its network from a fresh guest")
    args = parser.parse_args()
    if not args.public_telegram or args.cpu_accelerator != "kvm" or args.program.name != "Telegram":
        parser.error("requires --public-telegram, KVM and the original Telegram")
    files.CLIENT["validate"](args.program, files.CLIENT["PROGRAM"])
    files.CLIENT["validate"](args.system, files.CLIENT["SYSTEM"])
    dest = args.out.resolve()
    dest.mkdir(parents=True)
    result = dict(efi_sha256=hashlib.sha256(args.efi.read_bytes()).hexdigest(),
                  program_sha256=files.CLIENT["PROGRAM"][1])
    args.pkg = lambda path: files.BUILD["build"](path, args.efi, args.system, None, [args.program])
    with tempfile.TemporaryDirectory(prefix="orbita-public-") as path:
        args.out = Path(path) / "private"
        gui_fixture.run(args, partial(exercise, result=result), cpus=1, memory_mib=3072,
                        network=False, usb_boot=True, telegram_internet=True)
    (dest / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    if not result["bidirectional"]:
        raise RuntimeError("client did not demonstrate two-way TCP, see numeric report")
    print("DESKTOP_FILES_PUBLIC_TCP_PASS")


if __name__ == "__main__":
    main()
