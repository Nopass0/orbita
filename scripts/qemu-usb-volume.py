#!/usr/bin/env python3
"""Route report-only USB Consumer Control to the guest AC97 master mixer.

Both device and sound sink are synthetic, without USB or audio passthrough.
The verifier mounts the temporary OrbitaFS image read-only between changes.
"""
from contextlib import closing
from functools import partial
import struct
import subprocess
import zlib

from gui_fixture import arguments, gui, run
from test_kit_fixture import Kit, MODE
from usb_hid_keyboard import Keyboard
import usb_hid_receiver as wire

# An unnumbered, single 16-bit array selector on its own interface.
SELECTORS = bytes.fromhex("""
    05 0c 09 01 a1 01 15 00 26 ff 03 19 00 2a ff 03
    75 10 95 01 81 00 c0
""")
# Numbered one-bit controls on the same pipe as keyboard, vendor and mouse.
# A Play/Pause field between the two volume buttons is deliberately ignored.
BUTTONS = bytes.fromhex("""
    05 0c 09 01 a1 01 85 0f 15 00 25 01 75 01 95 04
    09 e9 09 cd 09 ea 09 e2 81 02 95 04 81 03 c0
""")


class Controls(Keyboard):
    def __init__(self, combo):
        super().__init__(combo=combo)
        self.pointer = self.pointer + BUTTONS if combo else SELECTORS
        self.combo = combo

    def press(self, key):
        if not self.interrupt.wait(5):
            raise RuntimeError("guest did not arm consumer endpoint") from self.failure
        if self.combo:
            data = bytes((15, {"up": 1, "play": 2, "down": 4, "mute": 8, None: 0}[key]))
        else:
            data = struct.pack("<H", {"up": 0xe9, "play": 0xcd, "down": 0xea, "mute": 0xe2, None: 0}[key])
        self.send(wire.INTERRUPT, struct.pack("<BBH", 0x82, 0, len(data)) + data)


def profile(verifier, root):
    record = subprocess.check_output([verifier, "read", root / "disk.img", "/etc/orbita-desktop.dat"],
                                     timeout=5)
    if (len(record) != 72 or record[:4] != b"OBDP" or record[4] not in (6, 7, 8)
            or zlib.crc32(record[:-4]) != int.from_bytes(record[-4:], "little")):
        raise AssertionError("invalid desktop profile")
    return record[11], bool(record[23] & 1), record[17:23]


def exercise(qmp, out, root, verifier, *, receiver):
    receiver.start()
    kit = Kit(qmp, out, root)
    kit.wait("test-kit ready")
    kit.wait("gui first frame")
    kit.wait("audio output = AC97 PCM 48000 Hz stereo", timeout=10)
    gui["desktop_baseline"](kit.capture, "home", timeout=70)
    receiver.attach()
    kit.wait("usb: Mouse port=" if receiver.combo else "usb: Hid port=", timeout=30)
    kit.key("ctrl", "alt", "t")
    kit.cycles()
    kit.text("open settings sound")
    kit.key("ret")
    kit.move(60, 660)
    kit.cycles()
    kit.capture("mixer")

    levels = None
    for action, expected in (("mute", (62, True)), ("up", (67, False)),
                             ("down", (62, False)), ("mute", (62, True))):
        offset = len(kit.serial.read_text(errors="replace"))
        receiver.press(action)
        if receiver.combo:
            receiver.bitmap()
            receiver.report(vendor=True)
            receiver.report(3, 0)
        receiver.press(action)
        receiver.press(None)
        receiver.press("play")
        receiver.press(None)
        kit.wait("desktop profile saved", offset, timeout=25)
        if not expected[1]:
            qmp.call("screendump", filename=str((out / f"{action}.ppm").resolve()))
        kit.cycles()
        current = profile(verifier, root)
        if current[:2] != expected or (levels is not None and levels != current[2]):
            raise AssertionError(f"unexpected master state after {action}: {current}")
        levels = current[2]
        print(f"{action} level={current[0]} mute={int(current[1])} app-levels={levels.hex()}", flush=True)
    kit.capture("muted")
    offset = len(kit.serial.read_text(errors="replace"))
    qmp.call("device_del", id="receiver")
    kit.wait("usb: detach port=", offset, timeout=30)
    kit.cycles()
    if profile(verifier, root) != current:
        raise AssertionError("unplug changed master output")
    if "Falling back to PC speaker" in kit.serial.read_text(errors="replace"):
        raise AssertionError("PCM output stopped")
    print(f"X86_64_USB_VOLUME_PASS combo={int(receiver.combo)}", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--combo", action="store_true", help="numbered buttons on a shared interrupt pipe")
    args = parser.parse_args()
    if not args.verifier.is_file():
        parser.error("build gui_workflow_disk")
    with closing(Controls(args.combo)) as receiver:
        fd = receiver.child.fileno()
        run(args, partial(exercise, receiver=receiver), desktop_mode=MODE, pass_fds=(fd,), devices=(
            "-device", "qemu-xhci,id=kit",
            "-chardev", f"socket,id=volume,fd={fd}",
            "-device", "usb-redir,chardev=volume,id=receiver,bus=kit.0,port=2",
            "-audiodev", "none,id=silent",
            "-device", "AC97,audiodev=silent",
        ))
