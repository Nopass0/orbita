#!/usr/bin/env python3
"""Run UEFI setup on disposable disk images only.

Use --case release-demo for the ordinary, uninstrumented distribution.
All other cases exercise a trace-enabled build from build-setup.py --trace.

Uses fresh OVMF variables for every boot. No host disks are opened by QEMU.
"""
from argparse import ArgumentParser
from collections import Counter
from contextlib import ExitStack, contextmanager
import hashlib
import json
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import time

HERE = Path(__file__).resolve().parent
helpers = runpy.run_path(str(HERE / "qemu-native-app.py"))
gui = runpy.run_path(str(HERE / "gui-smoke.py"))
Qmp, serial = helpers["Qmp"], helpers["read_serial"]
MIB = 1024 * 1024
PIN = "461703"  # This account only exists in the throwaway test disk.


def require(value, why):
    if not value:
        raise RuntimeError(why)


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def scratch(path, mib, *, occupied=False):
    with path.open("xb") as file:
        file.truncate(mib * MIB)
        if occupied:
            # A nonzero byte far from the MBR, partition tables and ESP.
            file.seek((mib - 2) * MIB + 117)
            file.write(b"\xa6")
    return path


def confirmed_digits(readings):
    """Use a strict majority of valid OCR results and reject a lone guess."""
    votes = Counter(d for d in readings if re.fullmatch(r"[0-9]{4}", d))
    if votes:
        digits, count = votes.most_common(1)[0]
        if count >= 2 and count * 2 > votes.total():
            return digits
    return None


def challenge(path):
    """Only OCR the public, one-time disk challenge on our own QEMU screen."""
    width, height, rgb = helpers["read_ppm"](path)
    scale = min(width / 930, height / 624, 1.65)
    x, y = round(width / 2 + scale * 142), round(height / 2 - scale)
    dx, dy = round(scale * 66), round(scale * 29)
    sample = b"".join(rgb[3 * (width * row + x - dx):3 * (width * row + x + dx)]
                      for row in range(y - dy, y + dy))
    # On a light theme the thin diagonal stroke of 3 can become a 5
    # at a single cutoff. Compare single-line and single-word readings,
    # retaining leading zeroes. Never try alternatives on the form.
    readings = []
    for threshold in (50, 100, 150):
        mono = bytes(0 if r < threshold else 255 for r in sample[0::3])
        image = f"P5\n{dx * 2} {dy * 2}\n255\n".encode() + mono
        for mode in ("7", "8"):
            result = subprocess.run(["tesseract", "stdin", "stdout", "--psm", mode, "-c",
                                     "tessedit_char_whitelist=0123456789"],
                                    input=image, capture_output=True, timeout=15, check=True)
            readings.append(result.stdout.decode().strip())
    digits = confirmed_digits(readings)
    if digits is not None:
        return digits
    raise RuntimeError(f"could not read the test disk identifier in {path}")


class Session:
    def __init__(self, proc, folder):
        self.proc, self.folder = proc, folder
        self.log = folder / "serial.log"
        self.q = Qmp(proc.stdout, proc.stdin)

    def wait(self, marker, offset=0, timeout=160):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            text = serial(self.log)
            helpers["check_panic"](text)
            if marker in text[offset:]:
                return text
            if self.proc.poll() is not None or "UEFI Interactive Shell" in text:
                break
            time.sleep(0.06)
        self.shot("unexpected")
        raise RuntimeError(f"missing {marker} in {self.log}\n{text[-850:]}")

    def shot(self, name):
        path = self.folder / f"{name}.ppm"
        self.q.call("screendump", filename=str(path))
        print("captured", path.name, flush=True)
        return path

    def press(self, *codes):
        self.q.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                    **{"hold-time": 45})
        time.sleep(.09)

    def enter(self, key, state=""):
        before = len(serial(self.log))
        self.press(key)
        return self.wait("orbita-setup: view " + state, before)

    def screen(self, name, marker=""):
        if marker:
            self.wait(marker)
        time.sleep(.7)
        return self.shot(name)

    def counters(self):
        return {row["device"]: [row["stats"][name] for name in
                                ("rd_bytes", "wr_bytes", "rd_operations", "wr_operations")]
                for row in self.q.call("query-blockstats") if row.get("device")
                in ("install", "sata", "nv", "vblk", "usb")}

    def check(self, writing=False):
        stats = self.counters()
        require({"install", "sata", "nv", "vblk"} <= stats.keys(), f"drives missing: {stats}")
        for disk, (_, nbytes, _, ops) in stats.items():
            if writing and disk == "install":
                require(nbytes > 0, "no writes to the selected disk")
            else:
                require(nbytes == ops == 0, f"unexpected writes to {disk}")
        (self.folder / "io.json").write_text(json.dumps(stats, indent=2) + "\n")


@contextmanager
def guest(args, name, disks, usb=None):
    folder = args.output / name
    folder.mkdir()
    variables = folder / "variables.fd"
    shutil.copyfile(args.variables, variables)
    command = [args.qemu, "-machine", "q35", "-accel", "tcg", "-cpu", "max", "-m", "1200M",
               "-smp", "3", "-display", "none", "-vga", "std", "-no-reboot", "-nic", "none",
               "-fw_cfg", "opt/ovmf/XResolution,string=1280",
               "-fw_cfg", "opt/ovmf/YResolution,string=800",
               "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
               "-drive", f"if=pflash,format=raw,file={variables}",
               "-device", "virtio-rng-pci", "-device", "qemu-xhci,id=xhci",
               "-serial", f"file:{folder / 'serial.log'}", "-boot", "strict=on", "-qmp", "stdio"]
    devices = {
        "sata": "ide-hd,bus=ide.0",
        "install": "ide-hd,bus=ide.1" + ("" if usb else ",bootindex=1"),
        "vblk": "virtio-blk-pci,disable-legacy=on",
        "nv": "nvme,serial=OrbitaGuard",
    }
    if name == "input":
        command += ["-device", "usb-mouse,bus=xhci.0,port=2,id=setupmouse"]
    if usb:
        devices["usb"] = "usb-storage,bus=xhci.0,port=1,bootindex=1"
    for label, kind in devices.items():
        path = usb if label == "usb" else disks[label]
        require(path.is_file() and path.parent == args.output and not path.is_symlink(),
                "test media must be disposable local files")
        command += ["-drive", f"if=none,format=raw,id={label},file={path}",
                    "-device", f"{kind},drive={label}"]
    with ExitStack() as stack, (folder / "qemu.log").open("wb") as log:
        receiver, fds = None, ()
        if name == "input-receiver":
            from setup_hid_receiver import PollingReceiver
            receiver = PollingReceiver(folder / "qemu.log")
            stack.callback(receiver.close)
            fds = (receiver.child.fileno(),)
            command += ["-chardev", f"socket,id=rx,fd={fds[0]}",
                        "-device", "usb-redir,chardev=rx,id=receiver,bus=xhci.0,port=2,debug=4"]
        proc = subprocess.Popen(command, pass_fds=fds, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log)
        try:
            if receiver:
                receiver.start()
            session = Session(proc, folder)
            if receiver:
                # Deliver descriptors before OVMF enumerates the USB bus.
                receiver.attach()
            session.receiver = receiver
            yield session
            session.q.call("quit")
            proc.wait(timeout=12)
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()


def welcome(session):
    """Wait for the default 1280x800 wizard to paint without serial hooks."""
    path = session.folder / "welcome.ppm"
    until = time.monotonic() + 120
    while time.monotonic() < until:
        log = serial(session.log)
        helpers["check_panic"](log)
        require("orbita-setup: view" not in log, "release image includes setup tracing")
        session.q.call("screendump", filename=str(path))
        w, h, rgb = helpers["read_ppm"](path)
        if (w, h) == (1280, 800):
            def sample(x, y):
                i = 3 * (y*w + x)
                return rgb[i:i+3]
            # These points straddle the blue illustration, selected
            # light-blue Demo tile and inactive white Install tile.
            r, g, b = sample(179, 240)
            dr, dg, db = sample(960, 288)
            if (r < 70 and g > 70 and b > 150 and db > dg > dr + 15
                    and db > 210 and min(sample(960, 486)) > 225):
                session.screen("welcome")
                return
        time.sleep(.45)
    raise RuntimeError(f"could not identify the USB welcome screen in {path}")


def native_commands(session, *, terminal_open):
    """Prove that the SDK volume and both ABIs survived this boot path."""
    log = serial(session.log)
    for marker in ("desktop: v8 runtime pinned (direct ORBIMG)", "desktop: v8 module protocol enabled"):
        require(marker in log, "missing " + marker)
    pipeline = runpy.run_path(str(HERE / "usb_commands.py"))
    pids = pipeline["commands"](session.q, session.folder, session.log, gui, terminal_open=terminal_open)
    (session.folder / "commands.json").write_text(json.dumps({"command_pids": pids}) + "\n")
    print("SETUP_COMMANDS_PASS", session.folder.name, *pids, flush=True)


def demo(session, release=False, expect_commands=False):
    if release:
        welcome(session)
    else:
        session.screen("welcome", "orbita-setup: view Home Demo")
    before = session.counters()
    if release:
        session.press("ret")
    else:
        session.enter("ret", "Booting")
    log = session.wait("gui timings backend=gop")
    if release:
        require("orbita-setup: view" not in log, "unexpected setup tracing")
    require("eligible drives=" not in log and "phase Scan" not in log, "demo inspected disks")
    for marker in ("RAM-only session", "RAM-only build", "from embedded live image"):
        require(marker in log, f"demo missing {marker}")

    def frame(name):
        return helpers["read_ppm"](session.shot(name))

    # The first completed scanout can still be the flat splash screen.
    gui["wait_for_gui_cycles"](session.log, 2, timeout=100)
    gui["desktop_baseline"](frame, "demo", timeout=60)
    if expect_commands:
        native_commands(session, terminal_open=False)
    session.check()
    after = session.counters()
    for label in ("install", "sata", "nv", "vblk"):
        require(before[label] == after[label], f"demo I/O on {label}")


def setup(session, occupied):
    session.screen("welcome", "orbita-setup: view Home Demo")
    session.enter("down", "Home Setup")
    session.enter("ret", "Locale Next")
    session.screen("locale")
    session.enter("ret", "Network Next")
    session.enter("ret", "Disk Drive(0)")
    session.screen("disks")
    require("eligible drives=2" in serial(session.log), "expected exactly two eligible drives")
    if not occupied:
        session.enter("down", "Disk Drive(1)")
    session.enter("ret", "Disk Next")
    session.enter("ret", "Partitions Size")
    session.enter("left", "Partitions Size")
    session.screen("partitions")
    session.enter("ret", "Owner Name")
    for value in ("aurora", PIN, PIN):
        for c in value:
            session.enter(c, "Owner")
        session.enter("ret")
    session.screen("review", "view Review Next")
    session.enter("ret", "Confirm Digits")
    digits = challenge(session.screen("confirm"))
    # The wrong four digits must leave all four targets unchanged.
    for c in f"{(int(digits) + 1) % 10000:04}":
        session.enter(c, "Confirm Digits")
    session.enter("ret", "Confirm Digits")
    session.check()
    for c in digits:
        session.enter(c, "Confirm Digits")
    session.enter("ret", "Working")
    session.wait("phase Scan")
    session.shot("scanning")
    marker = "view Failure Back" if occupied else "view Complete Reboot"
    log = session.wait(marker)
    session.screen("rejected" if occupied else "complete")
    require(PIN not in log, "credential in serial log")
    if occupied:
        require("operation stopped Occupied" in log and "phase System" not in log,
                "nonempty disk must stop before population")
    else:
        for phase in ("System", "Data", "Publish", "Done"):
            require(f"phase {phase}" in log, f"no {phase} phase")
    session.check(writing=not occupied)


def cold_boot(session, expect_commands=False):
    log = session.wait("gui timings backend=gop")
    for marker in ("installed SATA boot", "port=1", "ethernet=false", "from embedded system image",
                   "orbitafs medium=", "boots=1 "):
        require(marker in log, f"missing {marker}")
    session.screen("login")
    session.press("ctrl", "alt", "t")
    time.sleep(.6)
    terminal = "desktop: builtin terminal opened window="
    require(terminal not in serial(session.log), "shortcut opened a window while locked")
    session.press("ret")
    gui["wait_for_gui_cycles"](session.log, 2)
    locked = helpers["read_ppm"](session.screen("pin"))
    for digit in PIN:
        session.press(digit)
        time.sleep(.12)
    session.press("ret")
    session.wait("account offloaded to AP worker")
    # The account worker can finish while the scanout still shows the PIN.
    # Check visible regions after completed presentation cycles, not just logs.
    def frame(label):
        return helpers["read_ppm"](session.shot(label))

    gui["wait_for_gui_cycles"](session.log, 4, timeout=100)
    desktop = gui["desktop_baseline"](frame, "desktop", timeout=35)
    require(gui["sample_diff"](locked, desktop) > .08, "PIN is still on screen")
    session.press("ctrl", "alt", "t")
    session.wait(terminal, timeout=25)
    gui["wait_for_gui_cycles"](session.log, 3)
    opened = gui["desktop_baseline"](frame, "terminal", timeout=35)
    require(gui["sample_diff"](desktop, opened) > .04, "terminal is not visible")
    if expect_commands:
        native_commands(session, terminal_open=True)
    session.check(writing=True)


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("image", "code", "variables", "output"):
        parser.add_argument(key, type=Path)
    parser.add_argument("--archive", type=Path,
                        help="check ZIP contents against the USB copy before boot")
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--expect-commands", action="store_true",
                        help="also check a Win64 to Linux pipe with a V8 test kit and xxd-win, xxd, hello")
    input_cases = ("input", "input-keys", "input-receiver")
    parser.add_argument("--case", choices=("all", "demo", "occupied", "install", "release-demo", *input_cases),
                        default="all")
    args = parser.parse_args()
    if args.expect_commands and args.case not in ("all", "demo", "install"):
        parser.error("--expect-commands needs --case demo, install or all")
    args.output = args.output.resolve()
    inputs = [args.image, args.code, args.variables]
    if not all(p.is_file() for p in inputs) or any("," in str(p) for p in [*inputs, args.output]):
        parser.error("provide regular local files and paths without commas")
    if not shutil.which(args.qemu) or (args.case not in ("demo", "release-demo", *input_cases) and not shutil.which("tesseract")):
        parser.error("install QEMU and Tesseract")
    if args.case == "input-receiver":
        probe = subprocess.run([args.qemu, "-device", "usb-redir,help"], capture_output=True, timeout=20)
        if probe.returncode:
            parser.error("input-receiver requires QEMU's usb-redir device")
    args.output.mkdir(parents=True, exist_ok=False)
    usb = args.output / "stick.img"
    shutil.copyfile(args.image, usb)
    if args.archive is not None:
        check = runpy.run_path(str(HERE / "setup_archive.py"))["verify"]
        try:
            image_hash = check(args.archive, usb)
        except (OSError, ValueError) as exc:
            parser.error(str(exc))
        print("SETUP_ARCHIVE_PASS", image_hash, flush=True)
    disks = {kind: scratch(args.output / f"{kind}.raw", size, occupied=kind != "install")
             for kind, size in (("sata", 180), ("install", 160), ("vblk", 8), ("nv", 8))}
    initial = digest(disks["install"])
    kept = {p: digest(p) for p in [*inputs, usb, *(v for k, v in disks.items() if k != "install")]}
    cases = ("demo", "occupied", "install") if args.case == "all" else (args.case,)
    for case in cases:
        with guest(args, case, disks, usb) as session:
            if case in input_cases:
                inputs_test = runpy.run_path(str(HERE / "qemu-setup-input.py"))
                inputs_test["exercise"](session, helpers, mouse=case != "input-keys")
            elif case in ("demo", "release-demo"):
                demo(session, release=case == "release-demo", expect_commands=args.expect_commands)
            else:
                setup(session, case == "occupied")
        if case == "install":
            require(initial != digest(disks["install"]), "expected a new GPT")
            with guest(args, "no-usb", disks) as session:
                cold_boot(session, expect_commands=args.expect_commands)
        else:
            require(initial == digest(disks["install"]), "blank disk changed")
        for path, expected in kept.items():
            require(digest(path) == expected, f"unexpected change to {path}")
        label = case.upper().replace("-", "_")
        print(f"SETUP_{label}_PASS", flush=True)


if __name__ == "__main__":
    main()
