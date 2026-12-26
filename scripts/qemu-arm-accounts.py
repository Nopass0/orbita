#!/usr/bin/env python3
"""Exercise PIN, password, role and home isolation over two ARM64 EL1 boots.

Every input is a public, synthetic fixture. The disk lives only inside a new
temporary directory. This script does not attach network devices or request
access to existing volumes. No verifier bytes go to the output directory.
"""
from pathlib import Path
import runpy
import subprocess
import tempfile

from arm_fixture import Guest, arm, arguments, parse, require
from orbita_disk import create

accounts = runpy.run_path(str(Path(__file__).with_name("qemu-accounts.py")))
OWNER, SECOND = accounts["OWNER"], accounts["SECOND"]
PIN, PASSWORD = accounts["PIN"], accounts["PASSWORD"]
RECORD = accounts["RECORD"]
fraction, contrast = arm["fraction"], arm["contrast"]
GRID = arm["GRID"]
PROFILE = (62, 182, 415, 792)
PAD = [(x-27, y-24, x+27, y+24) for y in (480, 571, 662, 753) for x in (143, 240, 337)]


def on_cover(f):
    # Wait for the clock to reach full opacity. A slow first frame may be
    # unchanged for a while in TCG even though a transition is in progress.
    return sum(c > 238 for c in f[3*480*230+1:3*480*340:9]) > 1300


class Session(Guest):
    def __init__(self, args, root, phone, *, rng=True):
        super().__init__(args, root, phone, rng=rng)
        self.jobs = 0

    def users(self, n):
        record = self.expect(RECORD, lambda v: len(v) >= 16 and v[5] == n)
        users = accounts["records"](record)
        require(users[0] == (1000, 3, OWNER, "/home/user"), "incorrect owner record")
        salt = record[34:50]
        require(salt != bytes(16), "missing owner salt")
        if n == 2:
            require(users[1][:3] == (1001, 0, SECOND), "incorrect password account")
            require(users[1][3] != users[0][3], "the two homes must differ")
            second_salt = 34 + 70 + len(OWNER)
            require(record[second_salt:second_salt+16] not in (bytes(16), salt),
                    "per-user salts must differ")
        return users

    def completed(self):
        self.jobs += 1
        self.phone.wait_for("ARM64 account operation finished", self.jobs)
        self.phone.settle()

    def pad(self, name):
        return self.phone.frame(name, lambda f: all(contrast(f, region) > 40 for region in PAD)
                                and sum(c > 225 for c in f[3*480*455+1:3*480*780:9]) > 290)

    def unlock(self, prefix):
        self.phone.swipe(232, 1026, 235, 398)
        self.phone.settle()
        self.pad(prefix + "-pin")

    def type_code(self):
        # TCG can be slower than incoming touch reports on a busy host.
        # Confirm every masked digit visually before sending the next one.
        for index, digit in enumerate(PIN):
            key = int(digit) - 1
            self.phone.tap(143 + (key % 3) * 97, 480 + (key // 3) * 91)
            def filled(f):
                x = 180 + index * 24
                return all(f[(480 * 388 + x + d) * 3 + 1] > 190 for d in (-1, 0, 1))
            self.phone.frame("masked", filled)
        self.phone.tap(337, 753)
        self.phone.settle(2)

    def password(self, prefix):
        # A complete password and its repetition may otherwise queue more
        # than one VirtIO input ring when TCG has a slow scanout.
        def masked(frame, n):
            for y in range(386, 432):
                row = frame[3*(y*480+115)+1:3*(y*480+236):3]
                if all(abs(row[12*i] - row[12*i+6]) > 110 for i in range(n)):
                    return True
            return False

        if prefix == "repeat":
            self.phone.frame("password-confirmation", lambda f: not masked(f, 5))
        for start in (0, 5):
            for c in PASSWORD[start:start+5]:
                self.key(c)
            self.phone.frame(prefix + "-masked", lambda f: masked(f, start+5))
        self.key("ret")

    def enter_pin(self):
        # After the first on-screen pass, verify the same PIN over VirtIO
        # Keyboard. Both input paths must agree on its exact contents.
        self.line(PIN)
        self.completed()

    def logs(self):
        text = self.phone.log.read_text(errors="replace")
        for value in (OWNER, SECOND, PASSWORD, PIN, "OBAC"):
            require(value not in text, "unexpected credential data in UART log")
        for marker in ("ARM64 panic", "ARM64 fault", "disk error", "incomplete", "flushed=false"):
            require(marker not in text, "unexpected ARM64 guest error")
        require(text.count("Orbita Phone ARM64 EL1") == 1, "unexpected guest reset")


def first_account(s):
    p = s.phone
    p.wait_for("ARM64 OrbitaFS batch=")
    p.settle()
    require(s.read(RECORD) is None, "fresh test volume required")
    home = p.frame("automatic")
    p.tap(320, 905)
    p.settle()
    settings = p.frame("settings", lambda f: fraction(f, home, PROFILE) > 0.4)
    p.tap(140, 202)
    p.settle()
    intro = p.frame("account", lambda f: fraction(f, settings, PROFILE) > 0.05)
    p.tap(240, 263)
    p.settle()
    p.frame("create", lambda f: fraction(f, intro, PROFILE) > 0.36)
    s.line(OWNER)
    return home, intro, s.pad("choose-pin")


def enroll(s):
    p = s.phone
    home, intro, _ = first_account(s)
    s.type_code()
    s.pad("confirm")
    s.enter_pin()
    p.wait_for("ARM64 account record committed")
    p.wait_for("ARM64 account active")
    s.users(1)
    enrolled = p.frame("owner", lambda f: 100_000 < f.count(bytes.fromhex("171b24")) < 225_000
                       and fraction(f, intro, PROFILE) > 0.08)
    print("ARM64_ACCOUNT_ENROLL_PASS", flush=True)
    return home, enrolled


def privilege_and_lock(s, enrolled):
    p = s.phone
    p.tap(170, 625)
    s.pad("authorize")
    s.enter_pin()
    red = bytes.fromhex("b4233f")
    p.frame("temporary-root", lambda f: f[:3*480*42].count(red) > 150)
    p.tap(184, 284)
    p.settle()
    cover = p.frame("locked", lambda f: on_cover(f) and fraction(f, enrolled, PROFILE) > 0.38)
    s.key("ctrl", "alt", "t")
    p.settle()
    p.frame("blocked", lambda f: fraction(f, cover, PROFILE) < 0.045)
    s.unlock("lock")
    s.line("000000")
    s.completed()
    s.pad("rejected")
    s.enter_pin()
    p.frame("unlocked", lambda f: f.count(bytes.fromhex("171b24")) > 100_000
            and fraction(f, enrolled, PROFILE) < 0.035
            and f[:3*480*42].count(red) < 20)
    print("ARM64_ACCOUNT_LOCK_PASS", flush=True)


def add_password_user(s, enrolled):
    p = s.phone
    p.tap(385, 498)
    s.pad("authorize-new-user")
    s.enter_pin()
    p.frame("new-user", lambda f: contrast(f, (45, 720, 465, 985)) > 620
            and fraction(f, enrolled, PROFILE) > 0.2)
    s.key("tab")  # Switch the new user's method from passcode to password.
    p.settle()
    s.line(SECOND)
    p.settle()
    p.frame("new-password")
    s.password("new")
    p.settle()
    s.password("repeat")
    s.completed()
    p.wait_for("ARM64 account record committed", 2)
    users = s.users(2)
    p.frame("two-users", lambda f: f.count(bytes.fromhex("171b24")) > 80_000)
    return users[1][3]


def password_login(s, prefix):
    p = s.phone
    s.unlock(prefix)
    s.key("right")
    p.settle()
    p.frame(prefix + "-password", lambda f: contrast(f, (40, 729, 434, 971)) > 620)
    s.password(prefix)
    s.completed()


def second_session(s, home, secondary):
    p = s.phone
    p.tap(174, 353)
    p.settle()
    p.frame("switch-cover", on_cover)
    password_login(s, "switch")
    p.frame("second-home", lambda f: fraction(f, home, GRID) < 0.075)
    # Change only this user's appearance, then enable their local terminal.
    p.swipe(448, 12, 433, 654)
    p.wait_for("ARM64 panel visible=true")
    p.settle()
    p.tap(103, 395)
    p.settle()
    p.swipe(242, 1026, 242, 524)
    p.wait_for("ARM64 panel visible=false")
    p.settle()
    light = p.frame("second-light", lambda f: fraction(f, home, GRID) > 0.45)
    s.expect(secondary + "/.orbita-appearance", lambda v: len(v) == 8)
    require(s.read("/home/user/.orbita-appearance") is None, "owner settings changed")
    arm["mobile"]["developer_page"](p, enable=True, prefix="second-")
    p.tap(175, 298)
    p.settle()
    s.line("su")
    p.settle()
    s.line("id > identity")
    p.settle()
    p.frame("second-id")
    s.expect(secondary + "/identity", lambda v: v.strip() == b"uid=1001(kirill) gid=1001 login=kirill role=user")
    require(s.read("/home/user/identity") is None, "wrong physical home after switch")
    print("ARM64_ACCOUNT_SWITCH_PASS", flush=True)
    return light


def exercise(args, root):
    with arm["boot"](args, root, "accounts") as phone:
        session = Session(args, root, phone)
        home, profile = enroll(session)
        privilege_and_lock(session, profile)
        secondary = add_password_user(session, profile)
        light = second_session(session, home, secondary)
        session.logs()
    # Verification of an existing account never requires a new salt.
    with arm["boot"](args, root, "accounts-reboot", rng=False) as phone:
        session = Session(args, root, phone, rng=False)
        phone = session.phone
        phone.wait_for("ARM64 account record present")
        phone.settle()
        phone.frame("restart", lambda f: on_cover(f) and fraction(f, home, PROFILE) > 0.25)
        require(session.users(2)[1][3] == secondary, "user namespace changed on reboot")
        password_login(session, "reboot")
        phone.wait_for("ARM64 restored theme=light")
        phone.frame("reboot-second", lambda f: fraction(f, light, GRID) < 0.075)
        session.key("ctrl", "alt", "t")
        phone.settle()
        session.line("id > restored")
        phone.settle()
        phone.frame("reboot-id")
        session.expect(secondary + "/restored",
                       lambda v: v.strip() == b"uid=1001(kirill) gid=1001 login=kirill role=user")
        require(session.read("/home/user/restored") is None, "owner home overwritten")
        session.line("account switch")
        phone.settle()
        session.key("ret")
        phone.settle()
        session.key("left")
        phone.settle()
        session.pad("owner-pin")
        session.enter_pin()
        phone.frame("reboot-owner", lambda f: fraction(f, home, GRID) < 0.075)
        session.logs()
    print("ARM64_ACCOUNT_REBOOT_PASS", flush=True)


def without_rng(args, root):
    create(root / "phone.img", 32)
    with arm["boot"](args, root, "accounts-no-rng", rng=False) as phone:
        session = Session(args, root, phone, rng=False)
        _, _, prompt = first_account(session)
        session.type_code()
        session.pad("confirm")
        session.line(PIN)
        session.phone.settle()
        def entropy_failure(frame):
            red = frame[3*480*417:3*480*441]
            return sum(red[i] > 175 and red[i+1] < 150 for i in range(0, len(red), 3)) > 60
        refusal = session.phone.frame("entropy-error", entropy_failure)
        require(fraction(refusal, prompt, (69, 358, 412, 446), 26) > 0.008,
                "no reason displayed for entropy failure")
        require(session.read(RECORD) is None, "published a login without entropy")
        log = phone.log.read_text(errors="replace")
        for marker in ("account operation finished", "account record committed", "account active"):
            require(marker not in log, "unexpected credential operation without entropy")
        session.logs()
    print("ARM64_ACCOUNT_NO_RNG_PASS", flush=True)


def damaged_record(args, root):
    subprocess.run([args.verifier, "seed-invalid-account", root / "phone.img"],
                   check=True, timeout=8)
    with arm["boot"](args, root, "accounts-invalid") as phone:
        session = Session(args, root, phone)
        phone = session.phone
        phone.wait_for("ARM64 account record present")
        phone.settle()
        card = phone.frame("invalid-record", lambda f: contrast(f, (77, 463, 402, 505)) > 75)
        session.key("esc")
        session.key("ctrl", "alt", "t")
        phone.settle()
        # The wallpaper continues to fade independently of the fault card.
        protected = ((86, 437, 387, 545), (90, 579, 380, 618), (207, 413, 268, 451))
        phone.frame("invalid-blocked", lambda f: all(fraction(f, card, r) < 0.005 for r in protected))
        session.key("ret")
        phone.wait_for("ARM64 account record present", 2)
        phone.settle()
        phone.frame("invalid-retry", lambda f: fraction(f, card, (75, 535, 407, 568), 26) > 0.012)
        require(session.read(RECORD) == b"truncated fixture", "damaged record was overwritten")
        require("account active" not in phone.log.read_text(errors="replace"), "invalid login")
        session.logs()
    print("ARM64_ACCOUNT_CORRUPT_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--faults", action="store_true",
                        help="test only missing entropy and a malformed record on separate new disks")
    args = parse(parser)
    for scenario in (without_rng, damaged_record) if args.faults else (exercise,):
        with tempfile.TemporaryDirectory(prefix="orbita-arm-login-") as tmp:
            folder = Path(tmp)
            if scenario is exercise:
                create(folder / "phone.img", 32)
            scenario(args, folder)
