#!/usr/bin/env python3
"""Check a pinned MIT Android release in an offline Orbita phone guest.

Supply --apk and --apksig for a completely offline run. Only --download
authorizes fetching missing fixtures. The release file is never executed on
the host or installed on a real device. Its signature is checked using
Google's Android ApkVerifier, with only the pinned tool on the class path.
"""
import hashlib
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import urllib.request

import arm_fixture
import gui_fixture

HERE = Path(__file__).resolve().parent
android = runpy.run_path(str(HERE / "qemu-android.py"))
fraction, tap = android["fraction"], android["tap"]
require, arm = arm_fixture.require, arm_fixture.arm

# Appliberated, Hello World Self-Aware v1.1.0, MIT. See docs/apk-release.md.
APK = ("https://github.com/Appliberated/HelloWorldSelfAware/releases/download/"
       "v1.1.0/HelloWorldSelfAware-1.1.0-android.apk",
       120_512, "009b467109c4d48d4b00610b06f37f3a77eed75178fbaae344a111acc848cc41")
APKSIG = ("https://dl.google.com/dl/android/maven2/com/android/tools/build/apksig/"
          "8.8.2/apksig-8.8.2.jar",
          506_969, "c070ed1394629d74641aa0906f60b2ffa1ee77e6366a1f93437f59717b1aeb89")
SOURCE = "/home/user/Загрузки/Hello.apk"
SAVED = "/home/user/Android/com.appliberated.helloworldselfaware.apk"
SHEET = android["SHEET"]
MESSAGE = (86, 864, 394, 913)


def materialize(spec, output, source, download):
    url, size, digest = spec
    if source is None:
        require(download, "supply both fixtures or request --download")
        with urllib.request.urlopen(url, timeout=45) as stream:
            require(stream.geturl().startswith("https://"), "insecure download redirect")
            data = stream.read(size + 1)
    else:
        require(source.is_file(), "expected a regular input file")
        with source.open("rb") as stream:
            data = stream.read(size + 1)
    require(len(data) == size and hashlib.sha256(data).hexdigest() == digest,
            f"unexpected bytes for {output.name}")
    with output.open("xb") as stream:
        stream.write(data)


def fixtures(args, folder):
    apk = folder / "fixture.apk"
    tool = folder / "apksig.jar"
    materialize(APK, apk, args.apk, args.download)
    materialize(APKSIG, tool, args.apksig, args.download)
    subprocess.run(["java", "-Xmx96m", "-cp", tool, HERE / "fixtures/VerifyApk.java", apk],
                   cwd=folder, check=True, timeout=60)
    return apk


def four_lines(frame):
    # With TextAppearance.Large (22sp) and a 2.0 line spacing multiplier,
    # four distinct text bands must be visible and separated. The release
    # populates them from a string resource and three computed arguments.
    def bright(y):
        # Keep the system touch indicator, centred at x=76 while the
        # finger is down, outside the text measurement.
        return sum(v > 205 for row in range(y - 12, y + 12)
                   for v in frame[3*(row*480+100)+1:3*(row*480+380):3])
    return (all(bright(y) > 160 for y in (441, 495, 550, 604))
            and all(bright(y) < 70 for y in (468, 523, 577)))


def exercise(phone, read, wait, expected):
    require(read(SOURCE) == expected, "unchecked input file")
    before = android["review"](phone, False)
    require(read(SAVED) is None, "installed without approval")
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: fraction(f, before, SHEET, 35) > 0.022)
    require(read(SAVED) == expected and not four_lines(installed), "unexpected install state")
    interact(phone)
    require(read(SOURCE) == read(SAVED) == expected, "package changed during execution")


def interact(phone):
    """Ask the offline guest to run the already reviewed app."""
    tap(phone, 340, 944, 2)
    opened = phone.frame("release", four_lines)
    # A short tap never dispatches the long-click handler.
    tap(phone, 76, 525)
    phone.frame("short-tap", lambda f: four_lines(f) and fraction(f, opened, MESSAGE, 26) < 0.01)
    phone.move(76, 525)
    phone.button(True)
    try:
        toast = phone.frame("long-press", lambda f: four_lines(f)
                            and fraction(f, opened, MESSAGE, 26) > 0.038
                            and android["contrast"](f, MESSAGE, 72) > 180)
    finally:
        phone.button(False)
    phone.frame("restored", lambda f: four_lines(f) and fraction(f, opened, MESSAGE, 26) < 0.01
                and fraction(f, toast, MESSAGE, 26) > 0.03)


def check(args, folder, apk, *, name="release", runner=exercise, source=SOURCE, saved=SAVED,
          seed=None, channel=None):
    if seed is None:
        seed = {"release": "seed-external-apk=", "commons": "seed-commons-apk="}[name] + str(apk)
    expected = apk.read_bytes()
    if args.arm:
        subprocess.run([args.verifier, seed, folder / "phone.img"], check=True, timeout=12)
        from contextlib import ExitStack
        with ExitStack() as stack:
            devices = []
            if channel is not None:
                stack.callback(channel.close)
                devices = ["-device", "virtio-serial-device,id=handset,max_ports=4",
                           *channel.arguments(folder, bus=True)]
            base = stack.enter_context(arm["boot"](args, folder, name, devices=devices))
            if channel is not None:
                channel.start(base.proc)
            guest = arm_fixture.Guest(args, folder, base)
            guest.phone.settle()
            def installed():
                guest.expect(saved, lambda b: b == expected)
                arm_fixture.check_native(base.log.read_text(errors="replace"), review_only=True)

            runner(guest.phone, guest.read, installed, expected)
            text = base.log.read_text(errors="replace")
            arm_fixture.check_native(text, require_compute=False)
            require(text.count("Orbita Phone ARM64 EL1") == 1, "unexpected guest reset")
            for marker in ("ARM64 panic", "ARM64 fault", "flushed=false", "disk error"):
                require(marker not in text, "unexpected ARM64 guest error")
        print(f"ARM64_APK_{name.upper()}_PASS")
    else:
        def x86(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            disk = android["Disk"](root, verifier, source=source, example=apk, saved=saved)
            runner(phone, disk.read, lambda: disk.expect(True), expected)
            android["check_log"](phone)
        gui_fixture.run(args, x86, seed=seed, portrait=True, cpus=2, phone_channel=channel)
        print(f"X86_64_APK_{name.upper()}_PASS")


def phone_arguments(description, *, require_output=True):
    parser = gui_fixture.arguments(description, require_output=require_output)
    parser.add_argument("--arm", action="store_true", help="use the ARM64 EL1 guest")
    parser.add_argument("--image", type=Path, default=Path("target/orbita-phone-arm64.Image"))
    parser.add_argument("--ram", type=int, choices=(384, 512, 768, 1024), default=384)
    parser.add_argument("--cpus", type=int, choices=range(1, 5), default=None,
                        help="ARM64 vCPUs (default 1) or x86-64 --stream-launch vCPUs (default 2)")
    parser.set_defaults(qemu=None)
    return parser


def arguments(description):
    parser = phone_arguments(description, require_output=False)
    parser.add_argument("--download", action="store_true", help="fetch only missing input files")
    parser.add_argument("--verify-only", action="store_true", help="verify inputs without booting")
    return parser


def parse(parser):
    args = parser.parse_args()
    if args.out is None and not getattr(args, "verify_only", False):
        parser.error("--out is required when running the guest")
    if not args.arm and args.cpus is not None and not getattr(args, "stream_launch", False):
        parser.error("--cpus requires --arm or --stream-launch")
    if args.arm and args.cpus is None:
        args.cpus = 1
    if args.qemu is None:
        args.qemu = (os.getenv("QEMU_ARM_BIN", "qemu-system-aarch64") if args.arm else
                     os.getenv("QEMU_BIN", "qemu-system-x86_64"))
    return args


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--apk", type=Path, help="official unmodified v1.1.0 release")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    args = parse(parser)
    if not args.download and (args.apk is None or args.apksig is None):
        parser.error("supply --apk and --apksig, or explicitly request --download")
    with tempfile.TemporaryDirectory(prefix="orbita-release-") as temp:
        folder = Path(temp).resolve()
        apk = fixtures(args, folder)
        if not args.verify_only:
            check(args, folder, apk)
