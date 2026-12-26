#!/usr/bin/env python3
"""Exercise DownloadManager → HTTPS → explicit save, review and offline APK launch.

Requires a phone EFI that can reach the two GitHub release hosts, the matching
package image and pinned verification inputs. Never opens any host file other
than the fixtures in the selected guest. Reboot has no network interface.
"""
from pathlib import Path
import runpy
import tempfile
import time

import gui_fixture

HERE = Path(__file__).resolve().parent
archive = runpy.run_path(str(HERE / "qemu-apk-archive.py"))
content, web = archive["content"], archive["web"]
android, release, require = web["android"], web["release"], web["require"]
tap, fraction = android["tap"], android["fraction"]
fixture = HERE.parent / "crates/orbita-apk/tests/fetch/Fetch.apk"
source = "/home/user/Загрузки/Fetch.apk"
installed = "/home/user/Android/dev.orbita.fetch.apk"
incoming, target = web["source"], release["SAVED"]


def save_button(frame):
    # Save appears on the right of the live queue only for completed jobs.
    # The control is shorter than the mobile packages sheet's buttons.
    rows = []
    for y in range(100, 385):
        x = 3 * (480 * y + 278)
        rgb = frame[x:x + 3 * 144]
        if sum(b > 170 and b > g + 40 and b > r + 65
               for r, g, b in zip(rgb[::3], rgb[1::3], rgb[2::3])) > 52:
            rows.append(y)
    if 24 <= len(rows) <= 44 and rows[-1] - rows[0] < 46:
        return (rows[0] + rows[-1]) // 2


def exercise(phone, requester, result, expected, check):
    requester.expect(False)
    before = android["review"](phone, False)
    tap(phone, 340, 944, 2)
    requester.expect(True)
    confirmed = phone.frame("requester-installed", lambda f:
                            fraction(f, before, android["SHEET"], 35) > 0.022)
    tap(phone, 340, 944, 3)
    opened = phone.frame("fetch", lambda f:
                         fraction(f, confirmed, android["SHEET"], 35) > 0.07
                         and len(content["choices"](f)) == 1)
    button = content["choices"](opened)[0]

    def pending():
        require(result.read(incoming) is None and result.read(target) is None,
                "unexpected automatic save or installation")
        require(result.read(web["index"]) is None, "unexpected new browser history")

    for accept in (False, True):
        tap(phone, 240, button, 3)
        sheet = phone.frame("confirm" if accept else "cancel", web["link_action"])
        pending()
        phone.tap(349 if accept else 120, web["link_action"](sheet))
        if not accept:
            phone.settle(3)
            phone.frame("cancelled", lambda f: content["choices"](f) == [button])
            pending()

    phone.settle(2)
    # Dismissing the dialog alone must not count as a browser transition.
    phone.frame("queue-open", lambda f: not content["choices"](f)
                and fraction(f, opened, (35, 476, 445, 625), 12) > 0.08
                and not web["link_action"](f))
    deadline = time.monotonic() + 105
    while time.monotonic() < deadline:
        phone.settle()
        queue = phone.frame("queue-ready")
        if save_button(queue):
            break
    else:
        raise TimeoutError("no Save button in the native downloads queue")
    pending()
    y = save_button(queue)
    tap(phone, 347, y, 2)
    check(incoming, expected)
    check(web["index"], incoming.encode())
    result.expect(False)
    phone.frame("saved", lambda f: not save_button(f))
    tap(phone, 152, y, 2)
    review = phone.frame("review-release", lambda f: web["default_action"](f, content["action"]))
    result.expect(False)
    tap(phone, 340, 944, 2)
    result.expect(True)
    done = phone.frame("installed-release", lambda f: fraction(f, review, android["SHEET"], 35) > 0.022)
    require(not release["four_lines"](done), "automatic DEX launch")
    requester.expect(True)
    android["check_log"](phone)


def run(args):
    with tempfile.TemporaryDirectory(prefix="orbita-apk-manager-") as work:
        other = release["fixtures"](args, Path(work).resolve())
        if args.verify_only:
            return
        if not args.github_https:
            raise ValueError("--github-https is required for the guest network test")
        expected = other.read_bytes()

        def disks(root, verifier):
            return (android["Disk"](root, verifier, source, example=fixture, saved=installed),
                    android["Disk"](root, verifier, incoming, example=other, saved=target))

        def guest(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            check = gui_fixture.actions(qmp, out, root, verifier, "manager")[-1]
            exercise(phone, *disks(root, verifier), expected,
                     lambda name, data: check(name.removeprefix("/home/user/"), data))

        def offline(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            first, second = disks(root, verifier)
            first.expect(True)
            second.expect(True)
            reviewed = android["review"](phone, True)
            require(not release["four_lines"](reviewed), "opening review ran DEX")
            release["interact"](phone)
            first.expect(True)
            second.expect(True)
            android["check_log"](phone)

        gui_fixture.run(args, guest, seed="seed-fetch", network=True, portrait=True,
                        cpus=2, reboot=offline, offline_reboot=True)
    print("X86_64_APK_MANAGER_GITHUB_HTTPS_OFFLINE_PASS", flush=True)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--apk", type=Path, help="Hello World Self-Aware 1.1.0")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    parser.add_argument("--download", action="store_true", help="fetch missing pinned inputs")
    parser.add_argument("--verify-only", action="store_true", help="verify pinned inputs only")
    parser.add_argument("--github-https", action="store_true", help="permit the guest release request")
    run(parser.parse_args())
