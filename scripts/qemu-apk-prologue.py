#!/usr/bin/env python3
"""Measure an explicit Android Application prologue in an offline test image.

The only allowed input here is a pinned third-party Telegram-FOSS 10.14.3
beta release. Neither the package nor its native libraries run on the host.
The normal Phone build uses --stream-launch --release-card. Detailed guest
measurements require test-android-bootstrap on the selected platform.
"""
from pathlib import Path
import hashlib
import json
import re
import runpy
import subprocess
import tempfile
import time

import apk_foss_review
import apk_foss_stream
import arm_fixture
import check_android_native
import gui_fixture
import web_recording

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
android, require = release["android"], arm_fixture.require
APK = ("https://github.com/Telegram-FOSS-Team/Telegram-FOSS/releases/download/"
       "v10.14.3/TF-BETA-THERMATK-v10.14.3.apk", 125_978_938,
       "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd")
CERT = "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
PACKAGE = "org.telegram.messenger.beta"
SOURCE = apk_foss_review.SOURCE
FACTORY = "Landroidx/core/app/CoreComponentFactory;"
PARENT = "Lorg/telegram/messenger/ApplicationLoader;"
APP = "Lorg/telegram/messenger/ApplicationLoaderImpl;"
END = "stopped before attachBaseContext. No installation, permissions or Activity."
ATTACH_END = "stopped on application exception. No installation, permissions or Activity."
UTILITY = "Landroidx/multidex/MultiDex;"
ATTACH_METHODS = (
    (9416, 0xe03c8, 7, 2, 2, PARENT, "attachBaseContext"),
    (766, 0x59408, 21, 10, 11, UTILITY, "<clinit>"),
    (782, 0x590c8, 91, 12, 15, UTILITY, "isVMMultidexCapable"),
    (779, 0x598a0, 140, 21, 24, UTILITY, "install"),
)
ATTACH_STORES = (
    "141 installedApk=Set(size=0)",
    "133 IS_VM_MULTIDEX_CAPABLE=Boolean(false)",
)
FAILURE = ("uncaught method=779 unit=139 java.lang.RuntimeException "
           "MultiDex installation failed. SDK 0 is unsupported. Min SDK version is 4.")
MARKER = "APK prologue "
# Declared method ids, offsets, code units, services, steps and exact names.
METHODS = (
    (697, 0x57738, 4, 2, 2, FACTORY, "<init>"),
    (700, 0x57668, 11, 6, 6, FACTORY, "instantiateApplication"),
    (9409, 0xe032c, 22, 9, 13, PARENT, "<clinit>"),
    (9463, 0xdfc30, 4, 2, 2, APP, "<init>"),
    (9410, 0xe0368, 4, 2, 2, PARENT, "<init>"),
    (698, 0x57708, 15, 2, 3, FACTORY, "checkCompatWrapper"),
)
STORES = (
    "773 applicationInited=Boolean(false)",
    "780 lastKnownNetworkType=Int(-1)",
    "779 isScreenOn=Boolean(false)",
    "784 mainInterfacePaused=Boolean(true)",
    "787 mainInterfaceStopped=Boolean(true)",
    "778 externalInterfacePaused=Boolean(true)",
    "785 mainInterfacePausedStageQueue=Boolean(true)",
    "781 lastNetworkCheck=Long(-1)",
)


def methods(attach):
    return (*METHODS, *ATTACH_METHODS) if attach else METHODS


def totals(arm, attach=False):
    code = 1748 if arm else 1269
    if attach:
        # SDK_INT remains zero. The ApplicationInfo, synchronized file
        # set and ClassLoader helpers are linked but have no trace entry.
        code += 88 + 1792 + 1864 + 252 if arm else 62 + 1380 + 1321 + 179
        code += 2472 + 716 if arm else 1808 + 542
    return code, sum(m[3] for m in methods(attach)), sum(m[4] for m in methods(attach))


def expected(arm, attach=False):
    code, calls, steps = totals(arm, attach)
    tail = [
        "property=java.vm.version present=false",
        "Log.i MultiDex VM with version null does not have multidex support",
        "Log.i MultiDex Installing application",
        "SDK_INT=0 reads=2",
        *("field=" + item for item in ATTACH_STORES),
        f"factory returned={APP} entered=10 completed=8 calls={calls} steps={steps} stores=10 code={code}",
        f"BaseContext bound uid=1000 bytes={APK[1]}",
        FAILURE, ATTACH_END,
    ] if attach else [
        f"returned={APP} methods=6 calls={calls} steps={steps} stores=8 code={code}",
        END,
    ]
    return [
        f"verified v2 package={PACKAGE} " + ("primary-code-only" if attach else "primary-dex-only"),
        *(["loader files=6 classes=32710 application=1/2179"] if attach else []),
        f"file sha256={APK[2]}",
        f"certificate sha256={CERT}",
        *(f"method={i} offset={at:#x} units={units} calls={services} steps={cost} {owner}->{method}"
          for i, at, units, services, cost, owner, method in methods(attach)),
        "interface=Landroidx/core/app/CoreComponentFactory$CompatWrapped; getter=696 implemented=false",
        *("field=" + item for item in STORES),
        *tail,
    ]


def validate(log, arm, *, negative=False, attach=False):
    boot = "Orbita Phone ARM64 EL1" if arm else "UEFI entry reached"
    require(log.count(boot) == 1, "unexpected reset or wrong architecture")
    for bad in ("PANIC:", "Exception Type", "panicked at", "ARM64 panic", "ARM64 fault",
                "disk error", "flushed=false", "android offloaded to AP worker"):
        require(bad not in log, "guest fault or unintended review")
    if arm:
        require(log.count(arm_fixture.READY) == 1, "missing EL0 isolation")
    seen, rows, ready = [], [], not arm
    for line in log.splitlines():
        if line == arm_fixture.READY:
            ready = True
            continue
        if MARKER in line:
            rows.append(line.split(MARKER, 1)[1].rstrip())
        if "ARM64 APK " in line or check_android_native.PREFIX in line:
            require(ready and len(rows) == 1 and rows[0].startswith("refused "),
                    "native code ran before the negative control or after the final report")
        if "ARM64 APK " in line:
            match = arm_fixture.EVENT.fullmatch(line)
            require(arm and match, "unexpected EL0 record")
            seen.append(tuple(map(int, match.groups())))
        if check_android_native.PREFIX in line:
            match = check_android_native.ENTRY.fullmatch(line[line.index(check_android_native.PREFIX):].rstrip())
            require(not arm and match and 0 < int(match[1]) < 2**32, "bad ring 3 record")
            seen.append(tuple(map(int, match.groups()[1:4])))
    require(len(rows) >= 1 and rows[0].startswith("refused "), "missing negative control")
    if negative:
        require(not seen and len(rows) == 1, "rejected source entered an executor")
        return
    require(seen == [totals(arm, attach)], f"unexpected native event {seen}")
    require(rows[1:] == expected(arm, attach), f"unexpected boot method or store trace {rows}")
    # Report the verified guest counters, including the open caller when
    # the invoked method throws. The fixture above still pins both counts.
    pattern = (r"factory returned=\S+ entered=(\d+) completed=(\d+) " if attach
               else r"returned=\S+ methods=(\d+) ")
    summary = re.search("^" + pattern, "\n".join(rows[1:]), re.MULTILINE)
    require(summary, "guest omitted method counters")
    entered = int(summary[1])
    completed = int(summary[2]) if attach else entered
    code, calls, steps = seen[0]
    return {"architecture": "aarch64" if arm else "x86_64", "code_bytes": code,
            "calls": calls, "steps": steps, "methods": entered, "completed": completed,
            "stores": len(STORES) + (len(ATTACH_STORES) if attach else 0),
            "stop": "application exception in static Context method" if attach else "before attachBaseContext"}


def wait(phone, marker, *, seconds=120, count=1):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        text = phone.log.read_text(errors="replace")
        if text.count(marker) >= count:
            return text
        if text.count(MARKER + "refused ") > 1:
            raise RuntimeError("prologue refused, inspect serial.log")
        time.sleep(0.5)
    raise TimeoutError(f"guest did not reach {marker}")


def check_disk(verifier, disk, *, installed=False):
    with subprocess.Popen([verifier, "read", disk, SOURCE], stdout=subprocess.PIPE) as proc:
        digest = hashlib.file_digest(proc.stdout, "sha256").hexdigest()
        require(proc.wait(timeout=30) == 0 and digest == APK[2], "APK changed on disk")
    check_installation(verifier, disk, installed=installed)


def check_installation(verifier, disk, *, installed):
    directory = "/home/user/Android"
    files = subprocess.run([verifier, "list", disk, directory], capture_output=True, timeout=20)
    if not installed:
        require(files.returncode in (0, 3) and not files.stdout and not files.stderr,
                "unexpected Android installation or state")
        return
    # The attach probe deliberately leaves exactly one signed binding.
    name = PACKAGE + ".ref"
    require(files.returncode == 0 and not files.stderr and files.stdout == name.encode() + b"\0",
            "unexpected installed Android entries")
    binding = subprocess.run([verifier, "read", disk, directory + "/" + name],
                             capture_output=True, timeout=20)
    require(binding.returncode == 0 and not binding.stderr
            and binding.stdout == apk_foss_stream.receipt(APK, CERT, PACKAGE),
            "unexpected installed Android binding")


def frozen_trace(text):
    """Only the existing fixed read-only test attachment is supported."""
    traces = []
    tree = []
    for i, line in enumerate(text.splitlines()):
        if "ARM64 frozen home" in line:
            match = re.fullmatch(r"ARM64 frozen home stage=(mounted|restored|before|after) sectors=(0|[1-9][0-9]{0,12})", line)
            require(match, "malformed frozen read counter")
            traces.append((i, match[1], int(match[2])))
        elif "ARM64 frozen tree" in line:
            require(re.fullmatch(r"ARM64 frozen tree entries=[1-9][0-9]* failed=0", line),
                    "missing frozen workspace")
            tree.append(i)
        elif "ARM64 OrbitaFS restored=" in line or "ARM64 OrbitaFS batch=" in line:
            raise RuntimeError("unexpected writable mirror")
    require(len(traces) >= 2 and len(tree) == 1 and traces[0][0] < tree[0] < traces[1][0],
            "misplaced home volume")
    return traces


def frozen_metrics(text):
    """Confirm metadata-only restore and all APK I/O inside the positive probe."""
    traces = frozen_trace(text)
    require([row[1] for row in traces] == ["mounted", "restored", "before", "after", "before", "after"],
            "expected one immutable volume and two probes")
    mounted, restored, before, missing, selected, done = [row[2] for row in traces]
    require(0 < mounted == restored == before == missing == selected, "early application I/O")
    require(mounted < (APK[1] + 503) // 504 <= done - selected, "missing complete chain check")
    return {"boot_metadata_sectors": mounted, "restore_sectors": restored - mounted,
            "missing_file_sectors": missing - before, "probe_sectors": done - selected}


def exercise(phone, command, disk, verifier, arm, attach, *, frozen=False):
    action = "apk-prologue --attach " if attach else "apk-prologue "
    check_disk(verifier, disk)
    mobile = android["mobile"]
    mobile["developer_page"](phone, enable=True, prefix="prologue-")
    android["tap"](phone, 175, 298, 2)
    phone.frame("terminal", mobile["terminal_content"])
    command(action + "/home/user/missing.apk")
    validate(wait(phone, MARKER + "refused "), arm, negative=True)
    phone.settle()
    command(action + SOURCE)
    validate(wait(phone, MARKER + (ATTACH_END if attach else END), seconds=1200), arm, attach=attach)
    phone.settle(2)
    phone.frame("result")
    check_disk(verifier, disk)
    text = phone.log.read_text(errors="replace")
    report = validate(text, arm, attach=attach)
    if frozen:
        report["frozen_home"] = frozen_metrics(text)
    else:
        require("ARM64 frozen" not in text, "unexpected read-only volume")
    (phone.out / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print("APK_PROLOGUE_PASS", report, flush=True)


REFUSED = MARKER + "refused File unavailable in this home"
ADDED = (f"APK registration added {PACKAGE} version=49279 dex=6 bytes={APK[1]} "
         "uid=1000. Original file retained. No entry.")
OPENED = f"APK registration open {PACKAGE} version=49279 uid=1000 reused=true"
REMOVED = f"APK registration removed {PACKAGE} uid=1000. Original file untouched."


def registration_metrics(text):
    """Check every command separately, including its I/O and actual EL0 event."""
    lines = text.splitlines()
    traces = frozen_trace(text)
    require([stage for _, stage, _ in traces] == ["mounted", "restored"] + ["before", "after"] * 6,
            "expected one read-only boot and six registration commands")
    require(text.count("Orbita Phone ARM64 EL1") == 1 and lines.count(arm_fixture.READY) == 1
            and lines.index(arm_fixture.READY) < traces[2][0], "missing EL0 isolation or guest reset")
    for bad in ("PANIC:", "Exception Type", "panicked at", "ARM64 panic", "ARM64 fault",
                "disk error", "flushed=false", "android offloaded to AP worker", check_android_native.PREFIX):
        require(bad not in text, "unexpected fault, review or process")
    mounted = traces[0][2]
    chain = (APK[1] + 503) // 504
    require(0 < mounted < chain and traces[1][2] == mounted, "early package read")
    code, calls, steps = totals(True, True)
    native = f"ARM64 APK EL0 code={code} calls={calls} steps={steps}"
    opened = [OPENED] + [MARKER + row for row in expected(True, True)]
    reports = [[REFUSED], [ADDED], opened, opened, [REMOVED], [REFUSED]]
    previous, counts, records = mounted, [], []
    for i, rows in enumerate(reports):
        start, _, before = traces[2 + 2*i]
        finish, _, after = traces[3 + 2*i]
        require(before == previous and before <= after, "unaccounted disk reads or counter reset")
        previous = after
        counts.append(after - before)
        records.append(lines[start])
        if i in (2, 3):
            records.append(native)
        records.append(lines[finish])
        records.extend(rows)
    observed = [row for row in lines if any(key in row for key in
                (MARKER, "APK registration ", "ARM64 APK ", "ARM64 frozen home stage=before",
                 "ARM64 frozen home stage=after")) and row != arm_fixture.READY]
    require(observed == records, "registration, APK identity or native execution trace mismatch")
    missing, register, first, second, remove, denied = counts
    require(missing == remove == denied == 0, "rejected or removal request read the APK")
    require(register >= chain, "no complete initial chain verification")
    # At most two signed 64 KiB pages per ZIP marker, plus sector overlap.
    page_bound = 4 * ((65536 + 503) // 504 + 1)
    require(0 < first <= page_bound and 0 < second <= page_bound, "source lost or rescanned on open")
    return {"architecture": "aarch64", "package": PACKAGE, "version": 49279,
            "file_sha256": APK[2], "certificate_sha256": CERT, "dex": 6,
            "boot_metadata_sectors": mounted, "registration_sectors": register,
            "open_sectors": [first, second], "remove_sectors": remove,
            "missing_sectors": [missing, denied], "native_events": 2,
            "steps_per_event": steps, "calls_per_event": calls, "code_bytes": code,
            "stop": FAILURE, "activity_started": False}


def exercise_registration(phone, command, disk, verifier):
    check_disk(verifier, disk)
    mobile = android["mobile"]
    mobile["developer_page"](phone, enable=True, prefix="registration-")
    android["tap"](phone, 175, 298, 2)
    phone.frame("registration-terminal", mobile["terminal_content"])
    launch = f"--open {PACKAGE}"
    operations = [(launch, REFUSED, 1, "absent"),
                  (f"--install {SOURCE}", ADDED, 1, "added"),
                  (launch, MARKER + ATTACH_END, 1, "first"),
                  (launch, MARKER + ATTACH_END, 2, "second"),
                  (f"--remove {PACKAGE}", REMOVED, 1, "removed"),
                  (launch, REFUSED, 2, "denied")]
    for action, marker, occurrence, label in operations:
        command("apk-prologue " + action)
        wait(phone, marker, count=occurrence, seconds=1200 if marker == ADDED else 120)
        phone.settle(2)
        phone.frame("registration-" + label)
    check_disk(verifier, disk)
    result = registration_metrics(phone.log.read_text(errors="replace"))
    (phone.out / "registration.json").write_text(json.dumps(result, indent=2) + "\n")
    print("APK_REGISTRATION_PASS", result, flush=True)


def check(args, apk):
    require(apk.is_file() and not apk.is_symlink() and apk.stat().st_size == APK[1], "unexpected APK")
    with apk.open("rb") as stream:
        require(hashlib.file_digest(stream, "sha256").hexdigest() == APK[2], "incorrect APK bytes")
    if args.verify_only:
        print("APK_PROLOGUE_INPUT_PASS", APK[2], flush=True)
        return

    def seed(disk):
        subprocess.run([args.verifier.resolve(), "seed-android-prologue=" + str(apk.resolve()), disk],
                       check=True, timeout=120)

    def review(phone, key, command, read, disk):
        verifier = args.verifier.resolve()
        check_disk(verifier, disk)
        if args.stream_launch:
            report = apk_foss_stream.exercise(phone, read, android, APK, CERT, PACKAGE,
                                              apk_foss_stream.installed_totals(args.arm), arm=args.arm,
                                              cpus=args.cpus or 2, check_scan=args.check_scan,
                                              check_input=args.check_input,
                                              check_parallel_hashes=args.check_parallel_hashes,
                                              release_card=args.release_card)
            check_disk(verifier, disk)
            name = "release-card.json" if args.release_card else "stream.json"
            (phone.out / name).write_text(json.dumps(report, indent=2) + "\n")
            print("APK_RELEASE_CARD_PASS" if args.release_card else "APK_STREAM_PASS", report, flush=True)
            return
        report = apk_foss_review.exercise(phone, key, command, read, android, APK, arm=args.arm)
        check_disk(verifier, disk)
        (phone.out / "review.json").write_text(json.dumps(report, indent=2) + "\n")
        print("APK_FOSS_REVIEW_PASS", "arm64" if args.arm else "x86_64", APK[1], flush=True)

    if args.arm:
        with tempfile.TemporaryDirectory(prefix="orbita-prologue-arm-") as tmp:
            root = Path(tmp)
            seed(root / "phone.img")
            with arm_fixture.arm["boot"](args, root, "prologue", readonly=args.frozen_home) as base:
                guest = arm_fixture.Guest(args, root, base)
                guest.phone.settle()
                if args.register:
                    return exercise_registration(guest.phone, guest.line, guest.disk, guest.verifier)
                if args.review or args.stream_launch:
                    return review(guest.phone, guest.key, guest.line, guest.read, guest.disk)
                exercise(guest.phone, guest.line, guest.disk, guest.verifier, True, args.attach,
                         frozen=args.frozen_home)
        return

    def run(qmp, out, root, verifier):
        phone = android["Phone"](qmp, out, root)
        if args.record_stream:
            # The first scanout is already in portrait mode. Keep all QMP
            # users on the same lock until the last status is on screen.
            with web_recording.recording(qmp, out, gui_fixture.gui["read_ppm"],
                                         portrait=True, limit_s=600) as channel:
                phone.qmp = channel
                key, command, _, _ = gui_fixture.actions(channel, out, root, verifier, "prologue")
                disk = android["Disk"](root, verifier)
                review(phone, key, command, disk.read, root / "disk.img")
            require(not channel.truncated, "incomplete Phone recording")
            return
        key, command, _, _ = gui_fixture.actions(qmp, out, root, verifier, "prologue")
        if args.review or args.stream_launch:
            disk = android["Disk"](root, verifier)
            return review(phone, key, command, disk.read, root / "disk.img")
        exercise(phone, command, root / "disk.img", verifier, False, args.attach)
    gui_fixture.run(args, run, seed=seed, network=False, portrait=True, cpus=args.cpus or 2)


def main():
    parser = release["arguments"](__doc__)
    parser.add_argument("--apk", type=Path, help="original TF-BETA-THERMATK-v10.14.3.apk")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--register", action="store_true",
                      help="register, open twice, remove and check revocation on --arm --frozen-home")
    mode.add_argument("--attach", action="store_true", help="verify the original exception during attachBaseContext")
    mode.add_argument("--review", action="store_true", help="review both hashes and inspect the APK without executing it")
    mode.add_argument("--stream-launch", action="store_true",
                      help="confirm installation by reference, open twice and unlink from the ordinary Phone card")
    parser.add_argument("--release-card", action="store_true",
                        help="compare visible status and disk receipts on a regular Phone build")
    parser.add_argument("--check-input", action="store_true",
                        help="require measured APK review and signed DEX source counts on x86 or ARM64")
    parser.add_argument("--check-scan", action="store_true",
                        help="require measured x86 v2 review and the expected CPU path for --stream-launch")
    parser.add_argument("--record-stream", action="store_true",
                        help="capture a separate offline four-CPU KVM run of the pinned APK")
    parser.add_argument("--check-parallel-hashes", action="store_true",
                        help="require both full hash jobs on distinct spare APs with --stream-launch --cpus 4")
    parser.add_argument("--frozen-home", action="store_true",
                        help="use a fixed read-only ARM64 home and check sector counters")
    args = release["parse"](parser)
    if args.record_stream and (not args.check_parallel_hashes or args.cpu_accelerator != "kvm"
                               or not args.apk or args.download):
        parser.error("--record-stream requires the verified local --apk and --check-parallel-hashes on KVM")
    if args.release_card and (not args.stream_launch or args.check_input or args.check_scan
                              or args.check_parallel_hashes or args.verify_only):
        parser.error("--release-card requires --stream-launch without diagnostic switches")
    if args.check_parallel_hashes:
        if args.arm or args.cpus != 4 or not args.stream_launch or args.verify_only:
            parser.error("--check-parallel-hashes requires x86 --stream-launch --cpus 4 in a running guest")
        args.check_input = args.check_scan = True
    if args.check_input and not args.stream_launch:
        parser.error("--check-input requires --stream-launch")
    if args.check_scan and (args.arm or not args.stream_launch):
        parser.error("--check-scan requires x86 --stream-launch")
    if args.register and not (args.arm and args.frozen_home):
        parser.error("--register requires --arm --frozen-home")
    if args.stream_launch and args.frozen_home:
        parser.error("--stream-launch requires a writable home for the reference")
    if args.review and args.frozen_home:
        parser.error("--review requires a writable home for clipboard and metadata checks")
    if args.frozen_home and not args.arm:
        parser.error("--frozen-home requires --arm")
    if args.apk:
        check(args, args.apk)
    elif args.download:
        with tempfile.TemporaryDirectory(prefix="orbita-foss-") as folder:
            apk = Path(folder) / "release.apk"
            release["materialize"](APK, apk, None, True)
            check(args, apk)
    else:
        parser.error("supply --apk or explicitly request --download")


if __name__ == "__main__":
    main()
