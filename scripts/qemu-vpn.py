#!/usr/bin/env python3
"""Connect Orbita to a local BoringTun peer through the real VPN settings.

Only a new, temporary OrbitaFS image receives the single-use test profile.
The peer binds to host loopback and never forwards guest traffic.
"""
from pathlib import Path
import runpy
import subprocess

from gui_fixture import actions, arguments, gui, run
from test_kit_fixture import Kit, MODE

HERE = Path(__file__).resolve().parent
wait_for = runpy.run_path(str(HERE / "qemu-native-app.py"))["wait_for"]
mobile = runpy.run_path(str(HERE / "qemu-mobile.py"))


def main(exercise):
    parser = arguments(__doc__)
    parser.add_argument("--peer", type=Path, default=Path("target/debug/examples/gui_vpn_peer"))
    parser.add_argument("--phone", action="store_true")
    args = parser.parse_args()
    log = args.out.resolve() / "peer.log"
    peer = None

    def launch(path):
        nonlocal peer
        with log.open("x") as output:
            peer = subprocess.Popen([args.peer.resolve(), path], stdout=output)
        wait_for(log, 10, lambda s: "VPN_FIXTURE_READY" in s, "new test profile")

    try:
        run(args, lambda *params: exercise(*params, args.phone), seed=launch, network=True,
            portrait=args.phone, desktop_mode=None if args.phone else MODE)
    finally:
        if peer is not None:
            if peer.poll() is None:
                peer.terminate()
            peer.wait(timeout=5)


def open_security(qmp, out, root, verifier, phone):
    kit = Kit(qmp, out, root)
    device = None
    if phone:
        device = mobile["Phone"](qmp, out, root)
        mobile["developer_page"](device, enable=True, prefix="vpn-")
        device.tap(175, 298)
        device.settle(2)
    else:
        gui["wait_ready"](kit.serial, "software", 155)
        kit.key("ctrl", "alt", "t")
        kit.cycles(2)
    kit.text("open settings security")
    kit.key("ret")
    kit.cycles(3)
    return kit, device


def check_panel(shot, phone, stage):
    """Sample the status and the real action button, both on and off."""
    w, h, pixels = shot
    if (w, h) != ((480, 1040) if phone else MODE[:2]):
        raise AssertionError(f"unexpected VPN scanout {w}x{h}")
    left, top, width = (18, 142, 444) if phone else (420, 196, 606)
    green = blue = 0
    for dy in (*range(0, 60, 2), *range(280, 420, 2)):
        for x in range(left, left + width, 2):
            i = 3 * ((top + dy) * w + x)
            r, g, b = pixels[i:i + 3]
            if dy < 60:
                green += g > r + 54 and g > b + 22 and g > 130
            else:
                blue += b > g + 70 and b > 180 and g > 58
    active = stage in ("connected", "usage")
    connect_button = stage in ("preview", "off")
    if active != (green > 40) or connect_button != (blue > 1800):
        raise AssertionError(f"unexpected {stage} panel, green={green} blue={blue}")


def exercise(qmp, out, root, verifier, phone):
    kit, device = open_security(qmp, out, root, verifier, phone)
    _, _, _, persisted = actions(qmp, out, root, verifier, "vpn")
    click = device.tap if phone else kit.click
    move = device.move if phone else kit.move
    log = out / "peer.log"

    def capture(stage):
        if device:
            device.settle(2)
            data = device.frame("vpn-" + stage)
            check_panel((480, 1040, data), True, stage)
        else:
            check_panel(kit.capture("vpn-" + stage), False, stage)

    def reply(marker):
        wait_for(log, 35, lambda s: marker in s, marker)

    def tap(desktop, handheld):
        click(*(handheld if phone else desktop))

    capture("opened")
    tap((699, 291), (175, 239))
    kit.cycles()
    tap((652, 344), (155, 291))
    move(*((384, 98) if phone else (802, 182)))
    capture("preview")
    if "VPN_HANDSHAKE_REPLY" in log.read_text():
        raise AssertionError("preview connected without an explicit action")
    tap((730, 524), (214, 472))
    reply("VPN_HANDSHAKE_REPLY")
    capture("connected")
    kit.key("ctrl", "alt", "t")
    kit.cycles()
    kit.text("ping 10.83.0.2 > /home/user/vpn.txt")
    kit.key("ret")
    reply("VPN_ECHO_VERIFIED")
    data = persisted("vpn.txt")
    if not data.startswith(b"reply from 10.83.0.2: icmp_seq=1 (rx="):
        raise AssertionError("missing ICMP echo reply inside the tunnel")
    kit.key("alt", "f4")
    kit.cycles()
    tap((720, 474), (240, 422))
    capture("usage")
    tap((724, 584), (240, 532))
    move(*((384, 98) if phone else (833, 164)))
    capture("off")
    guest = kit.serial.read_text(errors="replace")
    mobile["verify_boot"](guest)
    if "PrivateKey" in guest or "PresharedKey" in guest:
        raise AssertionError("unexpected configuration in the guest log")
    print("X86_64_VPN_PASS", "phone" if phone else "desktop", flush=True)


if __name__ == "__main__":
    main(exercise)
