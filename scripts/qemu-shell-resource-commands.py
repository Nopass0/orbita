#!/usr/bin/env python3
"""Check shell resource commands through native GUI keyboard and the disposable guest disk."""

from pathlib import Path

from gui_fixture import actions, arguments, gui, run


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 180)
    key, command, capture, persisted = actions(qmp, out, root, verifier, "shell-resource")
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("ui path shell")
    capture("paths")  # Inspect both visible /system/ui/shell and /home/user/ui/shell.

    # Direct GUI command, not "sh -c" and not the reverse-order Interface command.
    command("ui edit shell")
    capture("edit")
    persisted("ui/shell/.source", b"user")
    stock = Path(__file__).resolve().parent.parent / "assets/ui/shell"
    for name in ("layout.html", "style.css"):
        persisted("ui/shell/" + name, (stock / name).read_bytes())

    # Deliberately invalidate only the disposable personal CSS, then verify reset
    # never destroys it. The stock resource is independently copied out by the guest.
    command("echo shellprobe > /home/user/ui/shell/style.css")
    persisted("ui/shell/style.css", b"shellprobe")
    command("ui reset shell")
    capture("reset")
    persisted("ui/shell/.source", b"system")
    persisted("ui/shell/style.css", b"shellprobe")
    command("cat /system/ui/shell/style.css > /home/user/shellstockproof")
    persisted("shellstockproof", (stock / "style.css").read_bytes())

    # Independent skin request must not select the shell resource files.
    command("ui shell edit")
    capture("interface")
    persisted("ui/shell/.source", b"system")
    persisted("ui/shell/style.css", b"shellprobe")
    print("SHELL_RESOURCE_GUI_BYTES_PASS; inspect paths frame and run nested workspace separately", flush=True)


if __name__ == "__main__":
    run(arguments(__doc__).parse_args(), exercise)
