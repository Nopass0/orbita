#!/usr/bin/env python3
"""Check USB controller and VM mouse status together on the Network page."""
from contextlib import ExitStack, closing
from functools import partial
from pathlib import Path
import runpy

from bluetooth_hci_mouse import Controller, PORT
from gui_fixture import arguments, gui, run
from test_kit_fixture import Kit, MODE
from usb_hci_adapter import Adapter

changed = runpy.run_path(str(Path(__file__).with_name("qemu-hardware.py")))["changed"]


def indicators(shot, checked):
    """The 8 px controller/mouse dots are vertically separated by 64 px."""
    width, _, pixels = shot

    def active(x, y, green):
        offset = (width * y + x) * 3
        r, g, b = pixels[offset:offset + 3]
        if green:
            return g > r + 55 and g > b + 20
        return b > g + 25 and b > r + 60

    common = [(x, y) for y in range(284, 583) for x in range(365, 590)
              if active(x, y, checked) and active(x, y + 64, True)]
    if not 26 <= len(common) <= 70:
        raise AssertionError(f"expected two status dots in settings, overlap={len(common)}")
    return tuple(sum(axis) // len(common) for axis in zip(*common))


def exercise(qmp, out, root, verifier, *, adapter, mouse):
    adapter.start()
    mouse.serve()
    kit = Kit(qmp, out, root)
    kit.wait("test-kit ready")
    kit.wait("gui first frame")
    kit.wait("virtual H4 mouse Ready")
    gui["desktop_baseline"](kit.capture, "home", timeout=70)
    adapter.attach()
    kit.wait("instance=1 awaiting consent", timeout=25)

    # Leave an existing inspector on a different filter. Network must
    # focus this inspector, clear the old filter and request no HCI data.
    kit.click(60, 660, twice=True)
    kit.cycles()
    kit.key("ctrl", "f")
    kit.text("missing")
    empty = kit.capture("previous-filter")
    kit.key("ctrl", "alt", "t")
    kit.cycles()
    kit.text("open settings network")
    kit.key("ret")
    kit.move(60, 660)
    kit.cycles()
    before = kit.capture("network-before")
    x, y = indicators(before, False)
    print(f"Bluetooth adapter row x={x}, y={y}", flush=True)
    kit.click(x + 75, y)
    kit.move(60, 660)
    kit.cycles()
    listing = kit.capture("inspector")
    if changed(empty, listing, (365, 218, 954, 274)) < 1000:
        raise AssertionError("opening the adapter failed to clear a stale filter")
    kit.click(510, 244)
    kit.move(60, 660)
    kit.cycles()
    kit.capture("expanded")
    if adapter.requests or adapter.interrupt.is_set() or adapter.failure:
        raise AssertionError("Settings authorized a command without consent") from adapter.failure

    adapter.allow = True
    kit.click(458, 338)
    kit.wait("HCI instance=1 state=Complete", timeout=25)
    kit.move(60, 660)
    kit.cycles()
    kit.capture("complete")
    kit.key("ctrl", "w")
    kit.cycles()
    after = kit.capture("network-after")
    if indicators(after, True) != (x, y):
        raise AssertionError("query caused the Settings rows to jump")
    if changed(before, after, (x + 15, y, x + 330, y + 31)) < 80:
        raise AssertionError("adapter subtitle did not change")

    mouse.disconnect()
    kit.wait("virtual H4 mouse Closed", timeout=25)
    kit.cycles()
    disconnected = kit.capture("network-disconnected")
    if changed(after, disconnected, (x - 7, y + 32, x + 330, y + 95)) < 80:
        raise AssertionError("virtual mouse remained connected")
    if changed(after, disconnected, (x - 7, y - 32, x + 330, y + 31)) > 16:
        raise AssertionError("virtual mouse modified USB controller state")
    offset = len(kit.serial.read_text(errors="replace"))
    qmp.call("device_del", id="bt")
    kit.wait("usb: detach port=", offset, timeout=25)
    kit.cycles()
    removed = kit.capture("network-removed")
    if changed(disconnected, removed, (x - 7, y - 32, x + 330, y + 95)) < 500:
        raise AssertionError("USB controller not removed from settings")
    if len(adapter.requests) != 2 or adapter.failure:
        raise AssertionError("expected exactly two authorized local commands") from adapter.failure
    print("X86_64_BLUETOOTH_SETTINGS_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    args = parser.parse_args()
    with ExitStack() as stack:
        adapter = stack.enter_context(closing(Adapter()))
        mouse = stack.enter_context(closing(Controller()))
        fds = adapter.child.fileno(), mouse.child.fileno()
        run(args, partial(exercise, adapter=adapter, mouse=mouse), desktop_mode=MODE, pass_fds=fds, devices=(
            "-device", "qemu-xhci,id=kit",
            "-chardev", f"socket,id=usb,fd={fds[0]}",
            "-device", "usb-redir,chardev=usb,id=bt,bus=kit.0,port=2",
            "-device", "virtio-serial-pci,id=lab,max_ports=2",
            "-chardev", f"socket,id=hci,fd={fds[1]}",
            "-device", f"virtserialport,id=mouse,bus=lab.0,nr=1,name={PORT},chardev=hci",
        ))
