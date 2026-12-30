"""Check the stock 480x1040 phone's Telegram FOSS card without running code."""
from hashlib import sha256
import time

import arm_fixture
import check_android_native

require = arm_fixture.require
HASH = "/home/user/fosshash"
INFO = "/home/user/fossinfo"
SOURCE = "/home/user/probe.apk"
HEADER = (
    "org.telegram.messenger.beta 10.14.3 (code 49279)",
    "label Telegram FOSS Beta",
    "source " + SOURCE,
    "minSdk 19 targetSdk 33",
    "activity org.telegram.ui.LaunchActivity",
    "dex 6 native ABI arm64-v8a, armeabi-v7a, x86, x86_64",
    "signature unverified, code unchecked, no permissions granted",
    "launcher alias org.telegram.messenger.DefaultIcon",
    "SEND text/plain org.telegram.ui.LaunchActivity",
    "custom Application requires Android framework",
    "metadata only, exceeds installer limits",
)


# Inside the left Back button on split cards and the neutral button on
# older review-only cards. The right side can now register a signed APK.
BACK = (78, 944)


def visible(frame, contrast, *, complete=False, split=False):
    """Only accept the metadata layout. The hash moves after v2 verification."""
    if len(frame) != 480 * 1040 * 3:
        return False

    def ink(left, y, right):
        return contrast(frame, (left, y - 11, right, y + 11), 50)

    # Before validation the right button must be absent. A checked
    # source may show two buttons. Digest rows are pinned separately.
    divided = ink(42, 945, 139) > 75 and ink(282, 945, 412) > 85
    if not (ink(90, 151, 293) > 720 and ink(90, 176, 289) > 360
            and ink(26, 240, 243) > 250 and ink(51, 873, 247) > 250
            and (divided or not split and ink(197, 945, 271) > 100)):
        return False
    if not complete:
        return True
    # A partially filled progress track must not count as either digest.
    return (ink(26, 312, 252) > 700 and ink(51, 894, 334) > (280 if divided else 630)
            and all(ink(26, y, 265) > 440 for y in (348, 384))
            and ink(401, 420, 433) > 25
            and all(ink(122, y, 250) > 290 for y in (456, 492)))


# Pixel reference for the stock theme. The five lines contain the verified
# v2 label, both certificate rows and both file rows. They are identical on
# x86-64 and ARM64. Keep the clock and the progress animation out of it.
ROWS = "f1ce28124559c37289dc81ab18dc46ac5043a00d4c14cf380857ce208401b404"


def verified_rows(frame):
    """Transient or partially presented frames are not ready to capture."""
    if len(frame) != 480 * 1040 * 3:
        return False
    ref = sha256()
    for center in (312, 348, 384, 456, 492):
        for y in range(center - 11, center + 11):
            ref.update(frame[(480*y+26)*3:(480*y+267)*3])
    return ref.hexdigest() == ROWS


def check_rows(frame):
    require(verified_rows(frame), "unexpected certificate or file hash on the stock APK card")


def validate(digest, info, expected, text, arm):
    require(digest in (expected.encode(), expected.encode() + b"\n"),
            "clipboard differs from pinned file SHA-256")
    # The inspector reads metadata separately and does not verify a signature.
    require(tuple(info.decode().splitlines()[:len(HEADER)]) == HEADER, "wrong APK metadata")
    require("APK prologue " not in text, "preview triggered application bootstrap")
    if arm:
        require(text.count("Orbita Phone ARM64 EL1") == 1, "unexpected reset")
        for marker in ("ARM64 panic", "ARM64 fault", "disk error", "incomplete", "flushed=false"):
            require(marker not in text, "ARM64 guest error")
        arm_fixture.check_native(text, review_only=True)
    else:
        check_android_native.check_preview(text)


def saved(read, path):
    until = time.monotonic() + 70
    while time.monotonic() < until:
        value = read(path)
        if value:
            return value
        time.sleep(0.35)
    raise TimeoutError("missing guest output " + path)


def inspect_card(phone, android, *, split=False):
    tap = android["tap"]
    difference, area = android["fraction"], android["CARD"]
    home = phone.frame("home")
    tap(phone, 404, 477)
    packages = phone.frame("packages", lambda f: difference(f, home, area) > 0.32)
    tap(phone, 167, 88)
    index = phone.frame("catalog", lambda f: difference(f, packages, area, 26) > 0.055)
    tap(phone, 155, 194, 2)
    phone.frame("card", lambda f: visible(f, android["contrast"])
                and difference(f, index, area) > 0.07, timeout=120)
    card = phone.frame("digest", lambda f: visible(f, android["contrast"], complete=True, split=split)
                       and verified_rows(f), timeout=1200)
    check_rows(card)
    # A completed signature changes both the action and its tap generation.
    time.sleep(0.6)
    phone.settle(2)
    return home, index, card


def exercise(phone, key, command, read, android, apk, *, arm):
    require(read(HASH) is None and read(INFO) is None, "stale review outputs")
    home, index, card = inspect_card(phone, android)
    mobile, tap = android["mobile"], android["tap"]
    difference, area = android["fraction"], android["CARD"]
    tap(phone, 414, 420, 2)
    phone.frame("copy")
    tap(phone, *BACK, 2)
    phone.frame("back", lambda f: difference(card, f, area) > 0.07
                and difference(index, f, area) < 0.02)
    phone.swipe(236, 1035, 237, 650)
    phone.frame("home-return", lambda f: difference(f, home, mobile["GRID"]) < 0.035)
    mobile["developer_page"](phone, enable=True, prefix="review-")
    tap(phone, 175, 298, 2)
    phone.frame("terminal", mobile["terminal_content"])
    # The host sends only the commands. All 64 hex digits must come from
    # the guest clipboard. No host clipboard or APK contents are pasted.
    for code in ("e", "c", "h", "o", "spc"):
        key(code)
    key("ctrl", "v")
    phone.settle(2)
    phone.frame("pasted")
    command(" > fosshash")
    phone.settle(2)
    digest = saved(read, HASH)
    command("android inspect " + SOURCE + " > fossinfo")
    phone.settle(3)
    info = saved(read, INFO)
    command("cat fossinfo | head 11")
    phone.settle(2)
    phone.frame("metadata")
    validate(digest, info, apk[2], phone.log.read_text(errors="replace"), arm)
    return {"architecture": "aarch64" if arm else "x86_64", "apk_bytes": apk[1],
            "clipboard_sha256": digest[:64].decode(), "metadata": HEADER, "executed": False}
