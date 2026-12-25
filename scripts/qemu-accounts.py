#!/usr/bin/env python3
"""Verify local enrollment, privilege and profile separation over two clean QEMU boots.

Only the disposable disk owned by gui_fixture is used. Passwords and PINs
are synthetic, deliberately public test inputs. No authentication material
is copied from the guest into the capture directory.
"""

from pathlib import Path
import runpy
import struct
import subprocess
import time
import zlib

from gui_fixture import actions, arguments, changed, gui, run

OWNER = "marina"
SECOND = "kirill"
PASSWORD = "willowleaf"
PIN = "384715"
RECORD = "/.orbita-accounts.dat"
FORM = (760, 330, 1160, 748)


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def records(data):
    """Validate the guest record independently without printing secrets."""
    require(16 <= len(data) <= 1024 and data[:5] == b"OBAC\x01", "invalid account header")
    require(zlib.crc32(data[:-4]) == int.from_bytes(data[-4:], "little"), "account CRC")
    require(PASSWORD.encode() not in data and PIN.encode() not in data, "plaintext in account file")
    users = []
    offset = 12
    for _ in range(data[5]):
        uid, flags, length, home = struct.unpack_from("<IBB16s", data, offset)
        offset += 70
        name = data[offset:offset + length].decode("utf-8")
        offset += length
        folder = "user" if home == bytes(16) else ".orbita-" + home[::-1].hex()
        users.append((uid, flags, name, f"/home/{folder}"))
    require(offset == len(data) - 4, "malformed account record")
    return users


class Guest:
    def __init__(self, qmp, out, root, verifier, prefix):
        self.qmp = qmp
        self.out = out
        self.root = root
        self.serial = root / "serial.log"
        self.verifier = verifier
        self.key, self.enter, _, _ = actions(qmp, out, root, verifier, prefix)
        self.prefix = prefix
        gui["wait_ready"](self.serial, "software", 110)
        self.tick()
        text = self.serial.read_text(errors="replace")
        for marker in ("paging: cr3 switched", "smp AP bring-up started_cpus=", "pointer = virtio-tablet"):
            require(marker in text, f"missing {marker}")

    def tick(self, count=1):
        gui["wait_for_gui_cycles"](self.serial, count=count, timeout=85)

    def capture(self, name):
        # Two guest heartbeats also fence the previous scanout in the
        # asynchronous compositor, even on a heavily loaded TCG host.
        self.tick(2)
        path = self.out / f"{self.prefix}-{name}.ppm"
        self.qmp.call("screendump", filename=str(path))
        shot = gui["read_ppm"](path)
        require(shot[:2] == (1920, 1080), "expected 1920x1080 GOP")
        print(f"captured {name}", flush=True)
        return shot

    def read(self, path):
        result = subprocess.run([self.verifier, "read", self.root / "disk.img", path],
                                capture_output=True, timeout=6)
        require(result.returncode in (0, 3), "unable to inspect disposable OrbitaFS")
        return result.stdout if result.returncode == 0 else None

    def await_file(self, path, match, label):
        until = time.monotonic() + 85
        while time.monotonic() < until:
            gui["disk_sync_count"](self.serial)
            value = self.read(path)
            if value is not None and match(value):
                print(f"verified {label}", flush=True)
                return value
            time.sleep(0.25)
        raise TimeoutError(f"guest did not persist {label}")

    def await_users(self, count, pin=False):
        blob = self.await_file(RECORD, lambda b: len(b) >= 16 and b[5] == count,
                               f"{count} local accounts")
        users = records(blob)
        require(users[0] == (1000, 3 if pin else 1, OWNER, "/home/user"), "owner identity")
        if count == 2:
            require(users[1][:3] == (1001, 2, SECOND), "new user identity")
            require(users[1][3] != users[0][3], "different private homes required")
        return users

    def id_file(self, home, file, expected):
        self.enter("id > /home/user/" + file)
        self.await_file(f"{home}/{file}", lambda b: b.strip() == expected.encode(), file)

    def wait_return(self, before, label, region=FORM, threshold=0.34):
        """Wait on the compositor. TCG time for Argon2 varies by host."""
        deadline = time.monotonic() + 85
        while time.monotonic() < deadline:
            gui["disk_sync_count"](self.serial)
            time.sleep(0.75)
            path = self.root / "frame.ppm"
            self.qmp.call("screendump", filename=str(path))
            current = gui["read_ppm"](path)
            if changed(before, current, region) < threshold:
                time.sleep(0.8)
                return
        raise TimeoutError(f"did not return to {label}")

    def terminal(self):
        self.key("ctrl", "alt", "t")
        self.tick()

    def check_log(self):
        text = self.serial.read_text(errors="replace")
        require("account offloaded to AP worker" in text, "credential work was not offloaded")
        require(text.count("UEFI entry reached") == 1, "unexpected restart")
        require(PASSWORD not in text and PIN not in text, "credential echoed to serial")


def enroll(qmp, out, root, verifier, *, shortcut=False):
    g = Guest(qmp, out, root, verifier, "first")
    require(g.read(RECORD) is None, "fresh disk expected")
    home = g.capture("automatic")
    g.terminal()
    terminal = g.capture("terminal")
    g.enter("account setup")
    setup = g.capture("setup")
    require(changed(terminal, setup, FORM) > 0.22, "setup form absent")
    g.enter(OWNER)
    g.tick()
    g.enter(PASSWORD)
    g.tick()
    g.enter(PASSWORD)
    g.await_users(1)
    g.wait_return(terminal, "terminal")
    g.id_file("/home/user", "ownerid", "uid=1000(marina) gid=1000 login=marina role=admin")
    g.enter("su")
    challenge = g.capture("reauth")
    require(changed(terminal, challenge, FORM) > 0.22, "root confirmation absent")
    g.enter(PASSWORD)
    g.wait_return(terminal, "administrator terminal")
    g.id_file("/home/user", "elevated", "uid=0(root) gid=0 login=marina role=admin")
    g.enter("echo granted > /etc/accountprobe")
    g.await_file("/etc/accountprobe", lambda b: b.strip() == b"granted", "root write")
    g.capture("root")
    if shortcut:
        g.key("meta_l", "l")
    else:
        g.enter("lock")
    cover = g.capture("lock")
    require(changed(terminal, cover, (760, 130, 1160, 438)) > 0.30, "lock did not shield applications")
    g.key("ret")
    prompt = g.capture("password")
    require(changed(cover, prompt, FORM) > 0.15, "password field absent")
    g.enter("incorrect")
    g.tick(3)
    wrong = g.capture("rejected")
    require(changed(wrong, terminal, FORM) > 0.22, "incorrect password opened desktop")
    g.enter(PASSWORD)
    g.wait_return(terminal, "unlocked terminal")
    g.id_file("/home/user", "revoked", "uid=1000(marina) gid=1000 login=marina role=admin")

    g.enter("account add")
    g.tick(2)
    g.enter(PASSWORD)
    g.wait_return(setup, "new user form", threshold=0.15)
    g.key("tab")
    g.enter(SECOND)
    g.tick()
    g.enter(PIN)
    g.tick()
    g.enter(PIN)
    users = g.await_users(2)
    g.wait_return(terminal, "administrator terminal")
    g.enter("account switch")
    g.tick(2)
    g.key("ret")
    g.tick()
    g.key("right")
    pad = g.capture("choose")
    require(changed(pad, prompt, FORM) > 0.04, "passcode picker absent")
    g.enter(PIN)
    g.wait_return(home, "fresh desktop", region=FORM, threshold=0.12)
    g.terminal()
    g.enter("su")
    g.tick()
    g.enter("echo denied > /etc/accountprobe")
    g.tick()
    g.id_file(users[1][3], "ownerid", "uid=1001(kirill) gid=1001 login=kirill role=user")
    require(g.read("/etc/accountprobe").strip() == b"granted", "unprivileged system write")
    require(g.read("/home/user/ownerid").startswith(b"uid=1000"), "other profile overwritten")
    g.capture("standard")
    g.check_log()


def reboot(qmp, out, root, verifier):
    g = Guest(qmp, out, root, verifier, "reboot")
    users = g.await_users(2)
    cover = g.capture("lock")
    g.key("ctrl", "alt", "t")
    still_locked = g.capture("blocked")
    require(changed(cover, still_locked, FORM) < 0.05, "launcher shortcut bypassed sign-in")
    g.key("ret")
    g.tick()
    g.enter(PASSWORD)
    first = gui["read_ppm"](out / "first-automatic.ppm")
    g.wait_return(first, "restored desktop", threshold=0.12)
    g.terminal()
    g.id_file("/home/user", "rebootid", "uid=1000(marina) gid=1000 login=marina role=admin")
    require(g.read(users[1][3] + "/ownerid").startswith(b"uid=1001"), "private home lost")
    g.enter("account settings")
    g.capture("settings")
    g.check_log()
    print("ACCOUNTS_DESKTOP_REBOOT_PASS", flush=True)


def type_phone_name(phone):
    for letter in OWNER:
        for i, row in enumerate(("qwertyuiop", "asdfghjkl", "zxcvbnm./")):
            if letter in row:
                phone.tap(6 + 468 * (row.index(letter) + 0.5) / len(row), 747 + 75 * i)
                break
    phone.tap(445, 971)  # Enter on the software keyboard.
    phone.settle(2)


def type_phone_code(phone):
    for digit in PIN:
        key = int(digit) - 1
        phone.tap(143 + (key % 3) * 97, 480 + (key // 3) * 91)
    phone.tap(337, 753)
    phone.settle()


def check_locked_devices(phone, cover, station, restored):
    """The indicator strip follows the simulated hardware even under the shield."""
    devices = runpy.run_path(str(Path(__file__).with_name("qemu-devices.py")))
    marker, fraction = devices["marker"], devices["fraction"]
    status = devices["status"]
    marker(phone, "device port Some(SimulatedModem)")
    marker(phone, "radio sim=Ready mode=4G")
    marker(phone, "battery Some(Battery { percent: 87")
    require(devices["contrast"](cover, status) >= 200, "lock indicators missing")
    if restored:
        return
    with station.lock:
        station.sim = "3g"
        station.battery = (12, True)
        station.send([station.power(), *station.radio().values()])
    marker(phone, "radio sim=Ready mode=3G")
    marker(phone, "percent: 12, direction: Charging")
    charging = phone.frame("mobile-lock-charging", lambda f: fraction(f, cover, status) > 0.065)
    start = len(phone.log.read_text(errors="replace"))
    with station.lock:
        station.sim = "4g"
        station.battery = (87, False)
        station.send([station.power(), *station.radio().values()])
    marker(phone, "radio sim=Ready mode=4G", start)
    marker(phone, "battery Some(Battery { percent: 87", start)
    phone.frame("mobile-lock-restored", lambda f: fraction(f, charging, status) > 0.065
                and fraction(f, cover, status) < 0.012)


def mobile_boot(qmp, out, root, verifier, *, restored=False, station=None):
    mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
    phone = mobile["Phone"](qmp, out, root)
    fraction = mobile["fraction"]
    g = Guest(qmp, out, root, verifier, "phone")
    area = (62, 182, 415, 792)
    if not restored:
        require(g.read(RECORD) is None, "fresh phone disk expected")
        home = phone.frame("mobile-home")
        phone.tap(320, 905)
        phone.settle()
        settings = phone.frame("mobile-settings", lambda f: fraction(home, f, area) > 0.4)
        phone.tap(140, 202)
        phone.settle()
        intro = phone.frame("mobile-account", lambda f: fraction(settings, f, area) > 0.05)
        phone.tap(240, 263)
        phone.settle(2)
        name = phone.frame("mobile-name", lambda f: fraction(intro, f, area) > 0.36)
        type_phone_name(phone)
        phone.frame("mobile-create", lambda f: fraction(name, f, (6, 712, 474, 1008)) > 0.44)
        type_phone_code(phone)
        type_phone_code(phone)
        g.await_users(1, pin=True)
        phone.settle()
        enrolled = phone.frame("mobile-enrolled")
        phone.tap(184, 284)
        phone.settle(2)
        cover = phone.frame("mobile-lock", lambda f: fraction(enrolled, f, area) > 0.38)
    else:
        g.await_users(1, pin=True)
        cover = phone.frame("mobile-restart")
    if station is not None:
        check_locked_devices(phone, cover, station, restored)
    phone.swipe(232, 1026, 235, 398)
    phone.settle(2)
    prefix = "mobile-reboot" if restored else "mobile"
    # Check all twelve foreground controls. The translucent card can be
    # almost indistinguishable from the selected dark wallpaper.
    keys = [(x - 27, y - 24, x + 27, y + 24) for y in (480, 571, 662, 753) for x in (143, 240, 337)]
    phone.frame(prefix + "-passcode", lambda f: all(mobile["contrast"](f, k) > 40 for k in keys))
    type_phone_code(phone)
    phone.settle()
    expected = gui["read_ppm"](out / ("mobile-home.ppm" if restored else "mobile-enrolled.ppm"))[2]
    phone.frame(prefix + "-unlocked", lambda f: fraction(expected, f, area) < 0.035)
    g.check_log()
    if restored:
        print("ACCOUNTS_PHONE_REBOOT_PASS", flush=True)


def run_phone(args):
    from functools import partial
    if not args.modem:
        run(args, mobile_boot, cpus=2, portrait=True, reboot=partial(mobile_boot, restored=True))
        return
    import socket
    import tempfile
    import threading
    import orbita_devices
    attach = runpy.run_path(str(Path(__file__).with_name("qemu-devices.py")))["attach"]
    first = orbita_devices.Modem()
    second = orbita_devices.Modem()
    with tempfile.TemporaryDirectory(prefix="orbita-lock-") as folder, socket.socket(socket.AF_UNIX) as server:
        path = str(Path(folder) / "port.sock")
        server.bind(path)
        server.listen(1)
        server.settimeout(60)

        def serve():
            attach(server, first)
            attach(server, second)

        service = threading.Thread(target=serve, daemon=True)
        service.start()
        run(args, partial(mobile_boot, station=first), cpus=2, portrait=True,
            devices=orbita_devices.arguments(f"socket,id=at,path={path.replace(',', ',,')}"),
            reboot=partial(mobile_boot, station=second, restored=True))
        service.join(timeout=5)
        require(not service.is_alive(), "unclosed virtual serial port")


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--phone", action="store_true", help="480x1040 phone scanout, touch events only")
    parser.add_argument("--super-lock", action="store_true", help="exercise the PS/2 Super+L shortcut instead of lock")
    parser.add_argument("--modem", action="store_true", help="also test battery and cellular status while locked")
    args = parser.parse_args()
    if args.modem and not args.phone:
        parser.error("--modem requires --phone")
    if args.phone:
        run_phone(args)
    else:
        from functools import partial
        run(args, partial(enroll, shortcut=args.super_lock), cpus=2, reboot=reboot)
