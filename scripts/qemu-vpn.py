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
    parser.add_argument("--shell", action="store_true",
                        help="exercise the VPN commands instead of the settings panel")
    parser.add_argument("--rules", action="store_true",
                        help="edit domain and IPv4 rules and verify a real tunneled ping")
    args = parser.parse_args()
    if args.rules and args.shell:
        parser.error("--rules needs the settings panel")
    if args.shell:
        exercise = exercise_shell
    log = args.out.resolve() / "peer.log"
    peer = None

    def launch(path):
        nonlocal peer
        with log.open("x") as output:
            peer = subprocess.Popen([args.peer.resolve(), path], stdout=output)
        wait_for(log, 10, lambda s: "VPN_FIXTURE_READY" in s, "new test profile")

    try:
        def scene(*params):
            if args.rules:
                return exercise(*params, args.phone, rules=True)
            return exercise(*params, args.phone)

        run(args, scene, seed=launch, network=True,
            portrait=args.phone, desktop_mode=None if args.phone else MODE)
    finally:
        if peer is not None:
            if peer.poll() is None:
                peer.terminate()
            peer.wait(timeout=5)


def open_terminal(qmp, out, root, phone):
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
    return kit, device


def open_security(qmp, out, root, verifier, phone):
    kit, device = open_terminal(qmp, out, root, phone)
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


def exercise_shell(qmp, out, root, verifier, phone):
    kit, _ = open_terminal(qmp, out, root, phone)
    _, _, _, persisted = actions(qmp, out, root, verifier, "vpn")
    log = out / "peer.log"

    def command(line, file=None):
        kit.text(line + (" > /home/user/" + file if file else ""))
        kit.key("ret")
        kit.cycles()
        if file:
            data = persisted(file)
            if any(key in data for key in (b"PrivateKey", b"PresharedKey", b"PublicKey")):
                raise AssertionError("unexpected key in VPN command output")
            return data.rstrip()

    if command("vpn list", "list.txt") != b"Local lab.conf":
        raise AssertionError("missing local VPN profile")
    info = command('vpn show "Local lab.conf"', "info.txt")
    if b"route=10.83.0.2/32" not in info or b"mode=split" not in info:
        raise AssertionError("missing split policy before connection")
    if "VPN_HANDSHAKE_REPLY" in log.read_text():
        raise AssertionError("inspection started a connection")
    command('vpn up "Local lab.conf"')
    wait_for(log, 35, lambda s: "VPN_HANDSHAKE_REPLY" in s, "WireGuard handshake")
    data = command("vpn ready && ping 10.83.0.2", "vpn.txt")
    if b"reply from 10.83.0.2: icmp_seq=1 (rx=" not in data:
        raise AssertionError("no echo reply over the authenticated tunnel")
    wait_for(log, 35, lambda s: "VPN_ECHO_VERIFIED" in s, "verified ICMP request")
    fields = command("vpn status", "state.txt")
    if not all(value in fields.splitlines() for value in (
        b"vpn=connected rx_bytes=56 tx_bytes=56",
        b"profile=Local lab.conf",
        b"route=10.83.0.2/32",
    )):
        raise AssertionError("missing connection, counters or active policy")
    if not phone:
        kit.capture("vpn-terminal")
    command("vpn down")
    if command("vpn status", "off.txt") != b"vpn=off":
        raise AssertionError("tunnel still active after vpn down")
    guest = kit.serial.read_text(errors="replace")
    mobile["verify_boot"](guest)
    if "PrivateKey" in guest or "PresharedKey" in guest:
        raise AssertionError("unexpected configuration in the guest log")
    print("X86_64_VPN_SHELL_PASS", "phone" if phone else "desktop", flush=True)


def exercise(qmp, out, root, verifier, phone, rules=False):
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
    if rules:
        def scroll(ticks):
            if phone:
                return
            kit.move(780, 395)
            for _ in range(abs(ticks)):
                qmp.call("input-send-event", events=[
                    dict(type="btn", data=dict(button="wheel-down" if ticks > 0 else "wheel-up",
                                                down=down)) for down in (True, False)
                ])
                kit.cycles()
            kit.cycles()

        tap((712, 574), (237, 523))
        kit.cycles()
        scroll(6)
        tap((711, 428), (239, 664))  # direct .ru and .su
        kit.cycles()
        tap((853, 341), (343, 572))  # Require the tunnel.
        tap((600, 382), (174, 617))
        kit.text("10.83.0.2")
        kit.cycles()
        tap((987, 388), (421, 619))
        move(*((385, 95) if phone else (362, 188)))
        kit.cycles(3)
        expected = b"direct .ru\ndirect .su\nvpn 10.83.0.2\n"
        file = "VPN/Local lab.conf.rules"
        if persisted(file) != expected:
            raise AssertionError("per-profile routing file differs")
        if device:
            device.frame("vpn-rules")
        else:
            kit.capture("vpn-rules")
        if "VPN_HANDSHAKE_REPLY" in log.read_text():
            raise AssertionError("editing rules connected the profile")
        scroll(-7)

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
    if rules:
        if persisted(file) != expected:
            raise AssertionError("disconnect changed the routing file")
        print("X86_64_VPN_RULES_PASS", "phone" if phone else "desktop", flush=True)
    guest = kit.serial.read_text(errors="replace")
    mobile["verify_boot"](guest)
    if "PrivateKey" in guest or "PresharedKey" in guest:
        raise AssertionError("unexpected configuration in the guest log")
    print("X86_64_VPN_PASS", "phone" if phone else "desktop", flush=True)


if __name__ == "__main__":
    main(exercise)
