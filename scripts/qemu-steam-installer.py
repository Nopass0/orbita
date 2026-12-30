#!/usr/bin/env python3
"""Exercise the pinned Debian installer through an explicit cancellation in offline Orbita."""

import hashlib
from pathlib import Path
import tempfile

import deb_command
from gui_fixture import actions, arguments, gui, run
from steam_bootstrap import DEBIAN, PINS

SCRIPT_SHA256 = "ad2b62fed8555d2e4c249a3e4c82587d1b1e07a90716b6c24962001269cf65ee"


def installer(package, work):
    """Read one regular member from a private copy of a pinned local DEB."""
    _, size, checksum = PINS["steam-installer"]
    with deb_command.regular(package).open("rb") as src:
        data = src.read(size + 1)
    if len(data) != size or hashlib.sha256(data).hexdigest() != checksum:
        raise ValueError("expected the pinned Debian steam-installer package")
    private = work / "source.deb"
    with private.open("xb") as dest:
        dest.write(data)
    result = None

    def accept(key, item, archive):
        nonlocal result
        if key.as_posix() != DEBIAN:
            return
        if result is not None or not item.isreg() or item.size != 8460 or item.mode & 0o6000:
            raise ValueError("unexpected installer member")
        with archive.extractfile(item) as src:
            result = src.read(item.size + 1)

    deb_command.archive_members(private, accept)
    if not result or hashlib.sha256(result).hexdigest() != SCRIPT_SHA256:
        raise ValueError("unexpected Debian installer content")
    script = work / "setup"
    with script.open("xb") as dest:
        dest.write(result)
    return script


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 180)
    key, _, capture, persisted = actions(qmp, out, root, verifier, "steam")
    if hashlib.sha256(persisted("setup")).hexdigest() != SCRIPT_SHA256:
        raise AssertionError("guest disk did not receive the original installer")
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)

    def send(*codes, hold):
        if len(codes) == 1:
            codes = {"$": ("shift", "4"), "?": ("shift", "slash"),
                     ";": ("semicolon",)}.get(codes[0], codes)
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    def command(line):
        gui["type_console_text"](line, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 2)

    # A redirected launcher has no interactive input. Verify that refusal
    # first, without replacing the installer or injecting its reply.
    pending = "Orbita OS: terminal question pending"
    cancelled = "Orbita OS: terminal question cancelled status=1"
    capture("terminal")
    command("sh setup > log; echo $? $zenityish > status")
    capture("redirected")
    persisted("status", b"1 yad")
    persisted("log", b"yad: interactive plain question required\n")
    command("cat log")
    command("test -e .steam/root/deb-installer; echo $? > before")
    persisted("before", b"1")
    if pending in serial.read_text(errors="replace"):
        raise AssertionError("an unattended script prompted for input")

    # The second call keeps its own control stack in the terminal tab.
    # Esc is the only key sent during the question. No networking is attached.
    command("sh setup")
    capture("question")
    log = serial.read_text(errors="replace")
    if log.count(pending) != 1 or cancelled in log:
        raise AssertionError("expected exactly one pending terminal question")
    key("esc")
    capture("cancelled")
    log = serial.read_text(errors="replace")
    if log.count(pending) != 1 or log.count(cancelled) != 1:
        raise AssertionError("the pending question did not return through cancellation")
    command("echo $? $zenityish > answer")
    persisted("answer", b"1 yad")
    for name in ("steam", "root"):
        command(f"readlink .steam/{name} > {name}target")
        persisted(name + "target", b"/home/user/.steam/debian-installation")
    command("test -d .steam/root; echo $? > directory")
    persisted("directory", b"0")
    command("test -e .steam/root/deb-installer; echo $? > pending")
    persisted("pending", b"1")
    capture("checked")
    log = serial.read_text(errors="replace")
    if log.count("UEFI entry reached") != 1 or any(tag in log for tag in gui["GUEST_FAILURES"]):
        raise AssertionError("expected one clean Orbita boot")
    print("STEAM_INSTALLER_OFFLINE_PASS installer_exit=1 links=2 dialog=yad reply=esc "
          "client_launched=false", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--deb", type=Path, required=True)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        script = installer(options.deb, Path(temp).resolve())
        run(options, exercise, seed=f"seed-sh={script}", network=False, cpus=1)
