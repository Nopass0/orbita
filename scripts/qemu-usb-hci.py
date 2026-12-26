#!/usr/bin/env python3
"""Check read-only, per-attachment Bluetooth HCI inspection at the real guest xHCI boundary."""
from contextlib import ExitStack, closing
from functools import partial
from pathlib import Path
import re
import runpy

from gui_fixture import actions, arguments, gui, run
from test_kit_fixture import Kit, MODE
from usb_hci_adapter import Adapter

changed = runpy.run_path(str(Path(__file__).with_name("qemu-hardware.py")))["changed"]
ROW = (365, 218, 959, 274)
DETAILS = (365, 281, 950, 360)


def inspect_report(data, mode, instance):
    lines = [row for row in data.decode().splitlines() if "BluetoothHCI" in row]
    if len(lines) != 1:
        raise AssertionError(f"inspector expected a single adapter, found {lines}")
    state = {
        "normal": "ready version=12 revision=4660 company=119 subversion=43981 le=1",
        "refused": "refused status=12", "timeout": "timeout", "idle": "idle",
    }[mode]
    pattern = rf"  port=\d+ slot=\d+ speed=1 1209:0070 BluetoothHCI instance={instance} state={state}"
    if not re.fullmatch(pattern, lines[0]):
        raise AssertionError(f"unexpected USB HCI state {lines[0]}")
    print(lines[0], flush=True)


def exercise(qmp, out, root, verifier, *, primary, replacement):
    primary.start()
    kit = Kit(qmp, out, root)
    persist = actions(qmp, out, root, verifier, "hci")[-1]

    def inventory(name, mode, generation):
        kit.key("ctrl", "alt", "t")
        kit.cycles()
        kit.text(f"usb devices > /home/user/{name}")
        kit.key("ret")
        kit.cycles()
        inspect_report(persist(name), mode, generation)
        kit.key("ctrl", "w")
        kit.cycles()

    def expect_fresh(adapter):
        if adapter.requests or adapter.interrupt.is_set() or adapter.failure:
            raise AssertionError("a new USB generation must stay idle until approved") from adapter.failure

    kit.wait("test-kit ready")
    kit.wait("gui first frame")
    gui["desktop_baseline"](kit.capture, "home", timeout=70)
    kit.click(60, 660, twice=True)
    kit.cycles()
    kit.key("ctrl", "f")
    kit.text("1209")
    empty = kit.capture("empty")
    primary.attach()
    kit.wait("instance=1 awaiting consent")
    kit.cycles()
    found = kit.capture("adapter")
    if changed(empty, found, ROW) < 1000:
        raise AssertionError("USB Bluetooth adapter missing")
    kit.click(510, 244)
    kit.move(60, 660)
    idle = kit.capture("before")
    if changed(found, idle, DETAILS) < 1200:
        raise AssertionError("adapter inspection details not shown")
    expect_fresh(primary)

    primary.allow = True
    offset = len(kit.serial.read_text(errors="replace"))
    kit.click(458, 338)
    kit.move(60, 660)
    if primary.mode == "normal":
        kit.wait("HCI instance=1 state=Complete", offset, timeout=25)
    elif primary.mode == "refused":
        kit.wait("HCI instance=1 state=Failed(Controller(12))", offset, timeout=25)
    else:
        kit.cycles(7)
    kit.cycles()
    complete = kit.capture("after")
    if changed(complete, idle, DETAILS) < 1000:
        raise AssertionError("controller status did not update")
    inventory("hciread", primary.mode, 1)
    expected = {"normal": [8, 6, 8, 6], "timeout": [], "refused": [6]}[primary.mode]
    if primary.packets != expected or len(primary.requests) != (2 if primary.mode == "normal" else 1):
        raise AssertionError("unexpected command or transfer count") from primary.failure

    offset = len(kit.serial.read_text(errors="replace"))
    qmp.call("device_del", id="bt")
    kit.wait("usb: detach port=", offset)
    kit.cycles()
    removed = kit.capture("removed")
    if changed(empty, removed, ROW) > 100:
        raise AssertionError("stale identity after removal")
    qmp.call("device_add", driver="usb-redir", chardev="second", id="bt2", bus="kit.0", port="2")
    replacement.start()
    replacement.attach()
    kit.wait("instance=2 awaiting consent", offset)
    kit.cycles()
    fresh = kit.capture("replacement")
    if changed(empty, fresh, ROW) < 1000 or changed(empty, fresh, DETAILS) > 100:
        raise AssertionError("replacement missing or inherited an expanded card")
    expect_fresh(replacement)
    inventory("hcinew", "idle", 2)
    expect_fresh(replacement)
    print("X86_64_USB_HCI_PASS " + primary.mode, flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--mode", choices=("normal", "timeout", "refused"), default="normal")
    args = parser.parse_args()
    if not args.verifier.is_file():
        parser.error("build gui_workflow_disk")
    with ExitStack() as stack:
        first = stack.enter_context(closing(Adapter(args.mode)))
        second = stack.enter_context(closing(Adapter()))
        fds = first.child.fileno(), second.child.fileno()
        run(args, partial(exercise, primary=first, replacement=second), desktop_mode=MODE, pass_fds=fds,
            devices=("-device", "qemu-xhci,id=kit",
                     "-chardev", f"socket,id=first,fd={fds[0]}",
                     "-device", "usb-redir,chardev=first,id=bt,bus=kit.0,port=2",
                     "-chardev", f"socket,id=second,fd={fds[1]}"))
