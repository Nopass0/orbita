#!/usr/bin/env python3
"""Check inherited Activity execution in the offline x86-64 or ARM64 phone.

The signed example is assembled with Android's D8 and aapt2. Its parent
initialises the title, its child provides the layout and button handler.
Use --multidex to load the parent from classes2.dex in the same APK.
With --steps-app the abstract parent is in a different Java package and
the title comes from Activity.getApplication().getPackageName(). The
parent creates the progress view and sets the increment for each tap.
With --steps-base the screen inherits its XML layout from a superclass
and supplies only the click callback. Its title comes from another DEX.
With --launch-base the screen checks that a four-level Application chain
attached the base context before onCreate across two DEX files.
With --launch-count the ledger is updated by static methods in classes2.dex
and the first screen can reset the count.
"""
from functools import partial
from pathlib import Path
import runpy
import tempfile

import arm_fixture
import check_android_native

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
android, require, tap = release["android"], release["require"], release["tap"]
fraction, contrast, SHEET = android["fraction"], android["contrast"], android["SHEET"]
APK = HERE.parent / "crates/orbita-apk/tests/inherited/Steps.apk"
SAVED = "/home/user/Android/dev.orbita.inherited.apk"
APP_APK = APK.parent.parent / "stepsapp/StepsApp.apk"
APP_SAVED = "/home/user/Android/dev.orbita.stepsapp.apk"
BASE_APK = APK.parent.parent / "stepsbase/StepsBase.apk"
BASE_SAVED = "/home/user/Android/dev.orbita.stepsbase.apk"
LAUNCH_APK = APK.parent.parent / "launchbase/LaunchBase.apk"
LAUNCH_SAVED = "/home/user/Android/dev.orbita.launchbase.apk"
COUNT_APK = APK.parent.parent / "launchcount/LaunchCount.apk"
COUNT_SAVED = "/home/user/Android/dev.orbita.launchcount.apk"
APP_TITLE = (56, 60, 305, 119)
TITLE = (56, 60, 205, 119)
HEADING = (90, 439, 390, 480)
DIGIT = (210, 490, 270, 542)
BUTTON = (132, 560, 347, 604)
# (service calls, metered steps) for construction, onCreate and both taps.
# Splitting the class definitions must preserve the same execution trace.
EVENTS = ((4, 4), (35, 39), (8, 9), (8, 9))
# Both onCreate bodies query the context. The parent's success path
# takes three identity tests and jumps over the literal error title.
# The base constructor writes the increment, and each tap reads it.
# Moving the creation of the TextView to the parent leaves onCreate's
# total unchanged. No services are omitted on either architecture.
APP_EVENTS = ((5, 6), (42, 50), (9, 10), (9, 10))
# Constructors (4), onCreate bodies (2), and both XML button taps.
BASE_EVENTS = ((9, 10), (16, 18), (8, 9), (8, 9))
# Application init + attach + onCreate share one protected root. Activity
# init, Activity onCreate and both taps still require separate events.
LAUNCH_EVENTS = ((72, 84), (2, 2), (27, 34), (8, 9), (8, 9))
# Both static helpers execute inside the single Application event.
COUNT_EVENTS = ((34, 37), (2, 2), (22, 26), (13, 14))


def counter(frame, number, *, application=False, reset=False):
    """Check the parent title, child content and each distinct numeral.

    The same 480x1040 font rasterizer is used on both targets. Also check
    the amount of ink in 1 and the full-width lower bar of 2. A moving mouse
    or a changed status clock must never count as a click.
    """
    if any(contrast(frame, area, 72) < pixels for area, pixels in
           ((TITLE, 520), (HEADING, 970), (BUTTON, 150 if reset else 540))):
        return False
    if application:
        # Compare from the same left margin so each scanline has the
        # same background. Only the package name extends past x=180.
        prefix = (56, 60, 180, 119)
        if contrast(frame, APP_TITLE, 72) - contrast(frame, prefix, 72) < 100:
            return False
    value = contrast(frame, DIGIT, 72)
    low, high = ((297, 337), (117, 157), (247, 287))[number]
    return (low <= value <= high
            and (contrast(frame, (210, 525, 270, 529), 72) >= 64) == (number == 2))


def check_steps(log, arm, count=None, *, application=False, base=False, launch=False, launch_count=False):
    """Check that each input has produced only its own native events."""
    if arm:
        records = [tuple(map(int, m.groups())) for line in log.splitlines()
                   if (m := arm_fixture.EVENT.fullmatch(line))]
    else:
        events, calls, compute, ms = check_android_native.check(log)
        records = [tuple(map(int, m.groups()[1:4])) for m in check_android_native.ENTRY.finditer(log)]
    expected = (COUNT_EVENTS if launch_count else LAUNCH_EVENTS if launch else BASE_EVENTS if base else
                APP_EVENTS if application else EVENTS)
    if count is None:
        count = len(expected)
    require(tuple(event[1:] for event in records) == expected[:count],
            f"expected {expected[:count]} after input, got {records}")
    require(len({event[0] for event in records}) == 1, "native Activity image changed")
    if count == len(expected):
        if arm:
            print(f"ARM64_INHERITED code={records[0][0]}")
        else:
            print(f"X86_64_INHERITED events={events} services={calls} compute={compute} ms={ms}"
                  f" code={records[0][0]}")


def exercise(phone, read, wait, expected, *, arm, source, application=False, base=False, launch=False,
             launch_count=False):
    saved = (COUNT_SAVED if launch_count else LAUNCH_SAVED if launch else BASE_SAVED if base else
             APP_SAVED if application else SAVED)
    show_package = application or launch or launch_count
    title = APP_TITLE if show_package else TITLE
    start = 3 if launch or launch_count else 2
    mode = dict(application=application, base=base, launch=launch, launch_count=launch_count)
    require(read(source) == expected, "different input file")
    before = android["review"](phone, False)
    require(read(saved) is None, "installed before approval")
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: fraction(f, before, SHEET, 35) > 0.022)
    require(read(saved) == expected, "installed package differs")
    check_native = arm_fixture.check_native if arm else check_android_native.check
    check_native(phone.log.read_text(errors="replace"), review_only=True)
    tap(phone, 340, 944, 2)
    name, first = ("one", 1) if launch_count else ("zero", 0)
    opened = phone.frame(name, lambda f: fraction(f, installed, SHEET) > 0.07
                         and counter(f, first, application=show_package, reset=launch_count))
    check_steps(phone.log.read_text(errors="replace"), arm, start, **mode)
    taps = (("reset", 0),) if launch_count else (("one", 1), ("two", 2))
    for index, (label, number) in enumerate(taps, 1):
        tap(phone, 367 if launch_count else 238, 582, 2)
        frame = phone.frame(label, lambda f: counter(f, number, application=show_package, reset=launch_count))
        require(all(fraction(frame, opened, area, 38) < 0.01 for area in (title, HEADING, BUTTON)),
                "unexpected layout change")
        require(read(saved) == read(source) == expected, "package changed while open")
        check_steps(phone.log.read_text(errors="replace"), arm, start + index, **mode)


def main():
    parser = release["phone_arguments"](__doc__)
    parser.add_argument("--multidex", action="store_true",
                        help="run StepsMulti with BaseActivity in classes2.dex")
    parser.add_argument("--steps-app", action="store_true",
                        help="check Application identity and inherited fields in StepsApp across two DEX files")
    parser.add_argument("--steps-base", action="store_true",
                        help="check inherited onCreate and the leaf XML handler in StepsBase")
    parser.add_argument("--launch-base", action="store_true",
                        help="check inherited Application startup and the launch ledger")
    parser.add_argument("--launch-count", action="store_true",
                        help="check static Application helpers in a second DEX and reset the counter")
    args = release["parse"](parser)
    if args.launch_count and (args.launch_base or args.steps_base or args.steps_app or args.multidex):
        parser.error("--launch-count selects its own two-DEX fixture")
    if args.launch_base and (args.steps_base or args.steps_app or args.multidex):
        parser.error("--launch-base selects its own two-DEX fixture")
    if args.steps_base and (args.steps_app or args.multidex):
        parser.error("--steps-base selects its own two-DEX fixture")
    if args.launch_count:
        apk, name, saved = COUNT_APK, "android_launchcount", COUNT_SAVED
    elif args.launch_base:
        apk, name, saved = LAUNCH_APK, "android_launchbase", LAUNCH_SAVED
    elif args.steps_base:
        apk, name, saved = BASE_APK, "inherited_base", BASE_SAVED
    elif args.steps_app:
        apk, name, saved = APP_APK, "inherited_application", APP_SAVED
    elif args.multidex:
        apk, name, saved = APK.with_name("StepsMulti.apk"), "inherited_multidex", SAVED
    else:
        apk, name, saved = APK, "inherited", SAVED
    source = "/home/user/Загрузки/" + apk.name
    seed = "seed-" + name.replace("_", "-")
    variant = (dict(launch_count=True) if args.launch_count else
               dict(application=args.steps_app, base=args.steps_base, launch=args.launch_base))
    with tempfile.TemporaryDirectory(prefix="orbita-steps-") as temp:
        release["check"](args, Path(temp).resolve(), apk, name=name, seed=seed,
                         runner=partial(exercise, arm=args.arm, source=source, **variant),
                         source=source, saved=saved)


if __name__ == "__main__":
    main()
