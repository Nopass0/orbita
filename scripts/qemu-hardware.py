#!/usr/bin/env python3
"""Verify the test-kit desktop inspector with a disposable xHCI mouse."""
from functools import partial

from gui_fixture import arguments, gui, run
from test_kit_fixture import Kit, MODE


def changed(before, after, area):
    x0, y0, x1, y1 = area
    stride = MODE[0] * 3
    a, b = before[2], after[2]
    return sum(
        abs(a[i] - b[i]) + abs(a[i + 1] - b[i + 1]) + abs(a[i + 2] - b[i + 2]) >= 20
        for y in range(y0, y1)
        for i in range(y * stride + 3 * x0, y * stride + 3 * x1, 3)
    )


def exercise(qmp, out, root, verifier, *, automatic=False):
    kit = Kit(qmp, out, root)
    kit.wait("test-kit ready")
    kit.wait("gui first frame")
    home = gui["desktop_baseline"](kit.capture, "home", timeout=60)
    # Fresh test-kit profile: Lab, projects, documents, downloads, Alpine,
    # the getting-started guide, then the shell-only Devices shortcut.
    kit.click(60, 660, twice=True)
    opened = kit.capture("devices")
    if gui["sample_diff"](home, opened) < .4:
        raise AssertionError("double-click did not open the inspector")
    kit.key("ctrl", "f")
    kit.text("0627")
    empty = kit.capture("empty")
    row = (365, 222, 960, 272)
    if changed(opened, empty, row) < 1500:
        raise AssertionError("filter did not remove other devices")
    qmp.call("device_add", driver="usb-mouse", bus="kit.0", port="2", id="receiver")
    kit.wait("vid=0627 pid=0001")
    kit.cycles()
    if not automatic:
        kit.key("f5")
    connected = kit.capture("connected")
    if changed(empty, connected, row) < 1500:
        raise AssertionError("hotplug did not produce a matching USB device")
    kit.click(535, 245)
    kit.move(60, 660)
    details = kit.capture("details")
    if changed(connected, details, (370, 280, 940, 315)) < 350:
        raise AssertionError("details row did not expand")
    qmp.call("device_del", id="receiver")
    kit.wait("usb: detach ")
    kit.cycles()
    if not automatic:
        kit.key("f5")
    detached = kit.capture("detached")
    if changed(empty, detached, row) > 80:
        raise AssertionError("detached USB receiver still visible")
    kit.key("ctrl", "f")
    kit.text("pci")
    pci = kit.capture("pci")
    if changed(empty, pci, row) < 1500:
        raise AssertionError("PCI filter did not bring back any rows")
    if automatic:
        print("X86_64_TEST_KIT_HOTPLUG_PASS", flush=True)
    print("X86_64_TEST_KIT_INSPECTOR_PASS", flush=True)


if __name__ == "__main__":
    options = arguments(__doc__)
    options.add_argument("--auto-refresh", action="store_true",
                         help="require automatic USB updates without F5")
    args = options.parse_args()
    run(args, partial(exercise, automatic=args.auto_refresh), desktop_mode=MODE,
        devices=("-device", "qemu-xhci,id=kit"))
