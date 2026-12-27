#!/usr/bin/env python3
"""Install, explicitly run and remove real Linux/Windows programs in offline Orbita.

Both boots use one fresh temporary OrbitaFS disk. Upstream binaries are
checksum-verified before seeding. No guest code is executed by the host.
"""
from hashlib import sha256
from pathlib import Path
import runpy
import subprocess
from tempfile import TemporaryDirectory
import time

from gui_fixture import actions, arguments, changed, gui, run, touch

UPSTREAM = runpy.run_path(str(Path(__file__).with_name("qemu-compat-upstream.py")))
WINDOW = runpy.run_path(str(Path(__file__).with_name("qemu-compat-window.py")))
require = WINDOW["require"]
MARKER = "compat offloaded to AP worker"
NATIVE = "Portable/gunzip.orbimg"
# Independent output of orbita-build import for the pinned klibc executable.
GUNZIP_IMAGE = "dad53e90ef3c9cca0f1fcce1f64437877dba01238bffe9578c272802e042a109"
PE = "Portable/xxd.exe"
BODY = (662, 384, 1190, 729)


def absent(root, verifier, name, *, wait=False):
    """Only an explicit missing-file result counts. A broken mount is an error."""
    until = time.monotonic() + (35 if wait else 0)
    while True:
        gui["disk_sync_count"](root / "serial.log")
        check = subprocess.run([verifier, "read", root / "disk.img", "/home/user/" + name],
                               check=False, capture_output=True, timeout=5)
        if check.returncode == 3:
            print("verified absent", name, flush=True)
            return
        require(check.returncode == 0, "disk verifier failed")
        require(time.monotonic() < until, "unexpected personal copy " + name)
        time.sleep(0.25)


class Desktop:
    def __init__(self, qmp, out, root, verifier, prefix):
        self.qmp = qmp
        self.serial = root / "serial.log"
        self.key, _, self.capture, self.persisted = actions(qmp, out, root, verifier, prefix)
        gui["wait_ready"](self.serial, "software", 120)
        self.key("ctrl", "alt", "t")
        self.wait()

    def wait(self):
        gui["wait_for_gui_cycles"](self.serial, 2)

    def no_worker(self):
        log = self.serial.read_text(errors="replace")
        require(not any(marker in log for marker in (MARKER, "native: Windows ring3", "native: Linux ring3")),
                "a review, installation or restart launched a program")

    def type_text(self, text):
        def send(*codes, hold):
            if len(codes) == 1 and codes[0] in ("P", "V"):
                codes = ("shift", codes[0].lower())
            self.qmp.call("send-key", keys=[dict(type="qcode", data=key) for key in codes],
                          **{"hold-time": hold})
        gui["type_console_text"](text, send)

    def command(self, text):
        self.type_text(text)
        self.key("ret")
        self.wait()

    def close(self):
        self.key("ctrl", "w")
        self.wait()

    def manage(self, program, label):
        self.command("compat open " + program)
        review = self.capture(label + "-review")
        touch(self.qmp, 1130, 411)
        confirmation = self.capture(label + "-confirmation")
        require(changed(review, confirmation, BODY) > 0.035, "no independent confirmation")
        return confirmation


def native_copy(ui, path=NATIVE):
    """Match the exact imported executable and its ABI, including after cold boot."""
    data = ui.persisted(path)
    require(data.startswith(b"ORBIMG\x02\x01") and len(data) == 29612
            and sha256(data).hexdigest() == GUNZIP_IMAGE,
            "personal copy differs from the independently imported program")
    return data


def install(qmp, out, root, verifier, programs):
    ui = Desktop(qmp, out, root, verifier, "install")
    programs["gunzip.orbimg"] = native_copy(ui, "gunzip.orbimg")
    absent(root, verifier, "gunzip")
    for filename, target, label in (("gunzip.orbimg", NATIVE, "linux"), ("xxd.exe", PE, "windows")):
        original = programs[filename]
        ui.persisted(filename, original)
        confirmation = ui.manage(filename, label)
        ui.no_worker()
        absent(root, verifier, target)
        y = WINDOW["button_row"](confirmation, (1005, 596, 1113, 720))
        touch(qmp, 1050, y)
        listing = ui.capture(label + "-catalog")
        require(changed(confirmation, listing, BODY) > 0.035, "no installed-program list")
        if target == NATIVE:
            native_copy(ui)
            absent(root, verifier, "Portable/gunzip.elf")
        else:
            ui.persisted(target, original)
        ui.persisted(filename, original)
        ui.no_worker()
        ui.close()
    WINDOW["verify_guest"](ui.serial)
    print("PORTABLE_INSTALL_PASS", flush=True)


def restore(qmp, out, root, verifier, programs):
    ui = Desktop(qmp, out, root, verifier, "restore")
    native_copy(ui)
    ui.persisted(PE, programs["xxd.exe"])
    ui.key("ctrl", "spc")
    ui.wait()
    ui.type_text("linux gunzip.orbimg")
    ui.wait()
    ui.capture("launcher-search")
    ui.no_worker()
    ui.key("ret")
    ui.wait()
    review = ui.capture("installed-review")
    ui.no_worker()
    # Even a previously installed copy must still be explicitly launched.
    touch(qmp, 850, 639)
    ui.type_text("-V")
    ui.wait()
    ui.no_worker()
    touch(qmp, 1024, 755)
    result = ui.capture("version")
    require(changed(review, result, BODY) > 0.02, "no application result")
    log = ui.serial.read_text(errors="replace")
    require(MARKER not in log and log.count("native: Linux ring3") == 1,
            "expected one native Linux process")
    ui.close()

    for name, command, profile, key in (
        ("inflated", f"compat run --stdin sample.gz {NATIVE} -c", "gunzip", "text"),
        ("decoded", f"compat run --stdin source.hex {PE} -r -p", "xxd", "decoded"),
    ):
        ui.command(command + " > " + name)
        data = ui.persisted(name)
        require(UPSTREAM["verify"](data, key, profile, True), "unexpected program output")
        print(name, data, flush=True)

    log = ui.serial.read_text(errors="replace")
    require(MARKER not in log and log.count("native: Linux ring3") == 2
            and log.count("native: Windows ring3") == 1, "unexpected portable execution path")
    ui.command("cat inflated decoded")
    ui.capture("outputs")
    confirmation = ui.manage(PE, "remove")
    ui.persisted(PE, programs["xxd.exe"])
    touch(qmp, 1050, 666)
    listing = ui.capture("after-remove")
    require(changed(confirmation, listing, BODY) > 0.035, "missing removal result")
    absent(root, verifier, PE, wait=True)
    native_copy(ui)
    ui.close()
    confirmation = ui.manage(NATIVE, "remove-linux")
    native_copy(ui)
    touch(qmp, 1050, 666)
    listing = ui.capture("after-remove-linux")
    require(changed(confirmation, listing, BODY) > 0.035, "missing native removal result")
    absent(root, verifier, NATIVE, wait=True)
    absent(root, verifier, "Portable/gunzip.elf")
    ui.persisted("xxd.exe", programs["xxd.exe"])
    ui.persisted("gunzip.orbimg", programs["gunzip.orbimg"])
    absent(root, verifier, "gunzip")
    WINDOW["verify_guest"](ui.serial)
    print("PORTABLE_REBOOT_RUN_REMOVE_PASS", flush=True)


def prepare(work, deb, xxd):
    UPSTREAM["prepare_debian"](deb, work, True)
    UPSTREAM["prepare_windows"](xxd, work, "xxd")
    return {"xxd.exe": (work / "xxd.exe").read_bytes()}


def main():
    parser = arguments(__doc__)
    parser.add_argument("--gunzip", type=Path, required=True, help="Debian trixie klibc-utils 2.0.14-1")
    parser.add_argument("--xxd", type=Path, required=True, help="xxd.exe from W64DevKit 2.12.1")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="orbita-portable-") as local:
        work = Path(local)
        programs = prepare(work, args.gunzip, args.xxd)
        run(args, lambda *a: install(*a, programs), reboot=lambda *a: restore(*a, programs),
            cpus=2, seed="seed-portable=" + str(work.resolve()))


if __name__ == "__main__":
    main()
