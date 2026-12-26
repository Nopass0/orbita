#!/usr/bin/env python3
"""Check a boot STALL, numbered NKRO, independent interfaces and Shift release."""
from contextlib import closing
from functools import partial
import time

from gui_fixture import actions, arguments, gui, run
from test_kit_fixture import Kit, MODE
from usb_hid_keyboard import Keyboard, chord


def exercise(qmp, out, root, verifier, *, keyboard, combo):
    keyboard.start()
    kit = Kit(qmp, out, root)
    persist = actions(qmp, out, root, verifier, "keys")[-1]

    def type_keys(text):
        for ch in text:
            modifier, usage = chord(ch)
            keyboard.bitmap(modifier, [usage])
            keyboard.bitmap()
            time.sleep(.15)

    kit.wait("test-kit ready")
    kit.wait("gui first frame")
    gui["desktop_baseline"](kit.capture, "home", timeout=70)
    keyboard.attach()
    kit.wait("interface=0 report=6kro id=0", timeout=30)
    kit.wait("interface=1 report=nkro id=9", timeout=30)
    if keyboard.protocol != ["boot-stall", "report-layout"]:
        raise AssertionError(f"unexpected boot interface transfers {keyboard.protocol}")

    # Only the receiver can open the terminal and enter the first command.
    keyboard.array(5, 0x17)  # Ctrl+Alt+T
    keyboard.array()
    kit.wait("ep=3 interface=0 bytes=8", timeout=25)
    kit.cycles()
    kit.capture("terminal")
    if combo:
        keyboard.report(vendor=True)
        keyboard.report(10, 0)
        kit.wait("ep=5 interface=1 bytes=8", timeout=25)

    type_keys("echo ")
    kit.wait("ep=5 interface=1 bytes=16", timeout=25)
    # Eight simultaneous non-modifier keys on report ID 9. A duplicate
    # report and an unrelated vendor report must not add extra presses.
    keyboard.bitmap(0, range(4, 12))
    if combo:
        keyboard.report(vendor=True)
    keyboard.bitmap(0, range(4, 12))
    keyboard.bitmap()
    type_keys(" > /home/user/nkro\n")
    data = persist("nkro")
    if data.rstrip(b"\n") != b"abcdefgh":
        raise AssertionError(f"unexpected bitmap echo {data!r}")
    type_keys("usb devices\n")
    kit.cycles()
    kit.capture("inventory")
    type_keys("usb devices > /home/user/keylayout\n")
    inventory = persist("keylayout").decode()
    pipes = ("Mouse Keyboard#9" if combo else "Keyboard if=1 report=nkro id=9")
    rows = [line for line in inventory.splitlines() if "1209:0069" in line]
    if len(rows) != 1 or "Keyboard if=0 report=6kro id=0" not in rows[0] or pipes not in rows[0]:
        raise AssertionError(f"missing split-interface keyboard state {rows}")
    print(rows[0], flush=True)

    # Prove that Shift was delivered before unplugging. Press and release
    # 'a' with Shift held, remove without a Shift release, then continue
    # with PS/2. A lost key-down or key-up changes the exact echoed bytes.
    type_keys("echo ")
    keyboard.bitmap(2, [4])
    keyboard.bitmap(2)
    kit.cycles()
    offset = len(kit.serial.read_text(errors="replace"))
    qmp.call("device_del", id="keyboard")
    kit.wait("usb: detach port=", offset, timeout=30)
    kit.cycles()
    kit.text("bc > /home/user/released")
    kit.key("ret")
    data = persist("released")
    if data.rstrip(b"\n") != b"Abc":
        raise AssertionError(f"modifier not delivered or stuck on unplug {data!r}")
    kit.capture("released")
    print(f"X86_64_USB_KEYS_PASS combo={int(combo)}", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--combo", action="store_true", help="add a split-report 12-bit pointer")
    args = parser.parse_args()
    if not args.verifier.is_file():
        parser.error("build gui_workflow_disk")
    with closing(Keyboard(combo=args.combo)) as receiver:
        fd = receiver.child.fileno()
        run(args, partial(exercise, keyboard=receiver, combo=args.combo),
            desktop_mode=MODE, pass_fds=(fd,), devices=(
                "-device", "qemu-xhci,id=kit",
                "-chardev", f"socket,id=kb,fd={fd}",
                "-device", "usb-redir,chardev=kb,id=keyboard,bus=kit.0,port=2",
            ))
