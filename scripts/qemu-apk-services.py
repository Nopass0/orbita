#!/usr/bin/env python3
"""Install signed SDK examples on an offline phone and verify real native returns.

Each invocation gets a fresh, isolated OrbitaFS. Device tests inspect both
the guest's visible status and the requests received on the private channel.
"""
from functools import partial
from pathlib import Path
from tempfile import TemporaryDirectory

import apk_phone_trace as trace
from orbita_haptics import Haptics

ROOT = Path(__file__).resolve().parents[1] / "crates/orbita-apk/tests"
DIGEST = {
    "stock": "032136cb3a48dd4f1ccb3df17fff391f8c75d7c27c34a9860c03fe727fad2cfb",
    "ballot": "6fb2d9478e2ea83258384cd7f970a91387e39bfdaefe6eeb11b4cae2de0162f5",
    "haptics": "77d893481e908380c340e4967093b1fa5ceb9212c7abf726fbf3092c4aee5144",
    "notices": "9a844b8b624c69ed8f6cd1cbe86e80d129845ff8bef0638c7b991d7d5676a147",
}
ROWS = {
    "stock": (428, ("Ship one each", "Fill bins", "Clear bins")),
    "ballot": (428, ("Vote Cedar", "Vote Pine", "Reset votes")),
    "haptics": (428, ("Pulse", "Cancel", "Refresh")),
    "notices": (397, ("Post", "Update", "Cancel", "Cancel all")),
}
WIDTHS = {
    "Ship one each": (101, 141), "Fill bins": (49, 78), "Clear bins": (71, 102),
    **{f"Bins {a}   Units {b}": (88, 149) for a, b in ((3, 6), (2, 3), (1, 1), (0, 0))},
    "Vote Cedar": (80, 108), "Vote Pine": (66, 93), "Reset votes": (82, 112),
    "Pulse": (32, 57), "Cancel": (45, 70), "Refresh": (51, 79),
    "Vibrator ready": (96, 161), "No vibrator": (73, 127),
    "Pulse requested": (115, 181), "Cancel requested": (123, 196),
    "Post": (27, 50), "Update": (49, 79), "Cancel all": (68, 99),
    "Parcel delivery": (92, 158), "Denied": (41, 82), "Ready for pickup": (114, 181),
    "Parcel collected": (109, 173), "Cancelled": (69, 113), "Cleared": (47, 88),
    **{f"Cedar {a}   Pine {b}": (95, 143) for a, b in ((0, 0), (1, 0), (1, 1), (2, 1))},
}

BALLOT = (
    ("opened", 944, "ballot", "Cedar 0   Pine 0", ((5, 6), (42, 45))),
    ("cedar", 482, "ballot", "Cedar 1   Pine 0", ((49, 52),)),
    ("pine", 544, "ballot", "Cedar 1   Pine 1", ((49, 52),)),
    ("second", 482, "ballot", "Cedar 2   Pine 1", ((49, 52),)),
    ("reset", 606, "ballot", "Cedar 0   Pine 0", ((38, 39),)),
)


STOCK = (
    ("opened", 944, "stock", "Bins 3   Units 6", ((5, 5), (75, 92))),
    ("first", 482, "stock", "Bins 2   Units 3", ((89, 110),)),
    ("second", 482, "stock", "Bins 1   Units 1", ((69, 83),)),
    ("empty", 482, "stock", "Bins 0   Units 0", ((49, 56),)),
    ("unchanged", 482, "stock", "Bins 0   Units 0", ((38, 41),)),
    ("refill", 544, "stock", "Bins 3   Units 6", ((67, 81),)),
    ("clear", 606, "stock", "Bins 0   Units 0", ((35, 37),)),
)

NOTICES = (
    ("opened", 944, "notices", "Parcel delivery", ((2, 2), (28, 35))),
    ("consent", 451, "permission", "Post permission", ((13, 21),)),
    ("denied", (126, 940), "notices", "Denied", ((11, 17),)),
    ("again", 451, "permission", "Post permission", ((13, 21),)),
    ("posted", (348, 940), "notices", "Ready for pickup", ((32, 46),)),
    ("updated", 513, "notices", "Parcel collected", ((34, 49),)),
    ("cancel", 575, "notices", "Cancelled", ((11, 15),)),
    ("post-again", 451, "notices", "Ready for pickup", ((34, 47),)),
    ("clear", 637, "notices", "Cleared", ((11, 17),)),
)


def tactile(case):
    present = case != "haptics-absent"
    variable = case == "haptics"
    status = "Vibrator ready" if present else "No vibrator"
    pulse = (16, 24) if variable else (14, 20) if present else (20, 24)
    steps = (
        ("opened", 944, "haptics", status, ((2, 2), (52, 57 if present else 56))),
        ("pulse", 482, "haptics", "Pulse requested" if present else status, (pulse,)),
        ("cancel", 544, "haptics", "Cancel requested", ((11, 14),)),
        ("refresh", 606, "haptics", status, ((18, 22 if present else 21),)),
    )
    return steps, Haptics(variable=variable) if present else None


def check_motor(motor):
    expected = [(80, 150 if motor.variable else None)]
    trace.require(motor.pulses == expected, f"unexpected motor output {motor.pulses}")
    # The 80 ms pulse may end naturally before the next tap. In that
    # case there is no live owner and no stop command is necessary.
    trace.require(motor.queries > 0 and not motor.active, "unprobed motor or active pulse")
    print("ACTUATOR_PASS", motor.queries, motor.pulses, motor.cancels, flush=True)


def visible(frame, screen, status, previous):
    if screen == "permission":
        # The system approval action is blue only once the sheet settles.
        fill = set()
        for row in range(860, 990):
            i = 3 * (480 * row + 398)
            r, g, b = frame[i:i + 3]
            if b > 170 and b > g + 40 and b > r + 65:
                fill.add(row)
        return {status: fill} if len(fill) >= 30 and 940 in fill else None
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if found is None:
        return None
    # Equal-width numbers alone do not prove the tap changed a counter.
    for old, mask in previous.items():
        if old != status and mask == found[status]:
            return None
    return found


def notifications(phone, read, wait, expected, **kwargs):
    """Open the OS shade, independently of status set by the APK."""
    frames = {}

    def snapshot(name):
        if name not in ("denied", "posted", "updated", "cancel", "clear"):
            return
        original = phone.frame(name + "-app")
        phone.swipe(37, 12, 49, 703)
        phone.settle(2)
        shade = phone.frame(name + "-shade", lambda f: trace.fraction(
            f, original, (11, 680, 468, 982), 25) > 0.60)
        frames[name] = shade
        phone.swipe(238, 1024, 240, 536)
        phone.settle(2)
        phone.frame(name + "-return", lambda f: trace.fraction(
            f, original, (30, 350, 456, 672), 35) < 0.015)

    trace.exercise(phone, read, wait, expected, snapshot=snapshot, **kwargs)
    verify_history(frames)


def verify_history(frames):
    """At 480x1040 check the actual card, not a change below its text."""
    header = (77, 208, 409, 239)
    body = (77, 239, 409, 270)
    following = (23, 288, 457, 436)

    def changed(a, b, area):
        return trace.fraction(frames[a], frames[b], area, 45)

    trace.require(changed("denied", "posted", header) > 0.05, "missing system notification")
    trace.require(changed("posted", "updated", header) < 0.012, "notice header replaced")
    trace.require(changed("posted", "updated", body) > 0.03, "notice did not update")
    trace.require(changed("posted", "updated", following) < 0.012, "duplicate notice")
    for state in ("cancel", "clear"):
        trace.require(changed("updated", state, header) > 0.05, "notice was not withdrawn")
        for area in (header, body, following):
            trace.require(changed("denied", state, area) < 0.013,
                          "unrelated notifications changed or cancellation failed")


def run(args, key, steps, channel=None):
    apk = ROOT / key / (key.capitalize() + ".apk")
    source = "/home/user/Загрузки/" + apk.name
    saved = f"/home/user/Android/dev.orbita.{key}.apk"
    exercise = notifications if key == "notices" else trace.exercise
    runner = partial(exercise, arm=args.arm, source=source, saved=saved, digest=DIGEST[key],
                     steps=steps, visible=visible, marker=args.case.upper() + "_NATIVE_PASS")
    with TemporaryDirectory(prefix="orbita-sdk-") as temp:
        trace.release["check"](args, Path(temp).resolve(), apk, name="android_" + args.case,
                               seed="seed-android-" + key, runner=runner, source=source,
                               saved=saved, channel=channel)


def main():
    parser = trace.release["phone_arguments"](__doc__)
    parser.add_argument("--case", choices=("ballot", "stock", "notices", "haptics", "haptics-fixed", "haptics-absent"), required=True)
    args = trace.release["parse"](parser)
    if args.case == "ballot":
        run(args, "ballot", BALLOT)
    elif args.case == "stock":
        run(args, "stock", STOCK)
    elif args.case == "notices":
        run(args, "notices", NOTICES)
    elif args.case.startswith("haptics"):
        steps, motor = tactile(args.case)
        run(args, "haptics", steps, motor)
        if motor is not None:
            check_motor(motor)


if __name__ == "__main__":
    main()
