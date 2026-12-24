#!/usr/bin/env python3
"""Run one unmodified CommonsWare example in a fresh offline Orbita guest.

Only original application sources, resources and fixed Android SDK tools
are accepted. No build scripts or application code run on the host.
"""
from pathlib import Path
import runpy
import tempfile

commons = runpy.run_path(str(Path(__file__).resolve().with_name("qemu-apk-commons.py")))
release, android = commons["release"], commons["android"]
tap, require, fraction = commons["tap"], commons["require"], commons["fraction"]
contrast, SOURCE = commons["contrast"], commons["SOURCE"]

# Copyright (c) 2008–2012 CommonsWare, LLC. Apache License 2.0.
# https://github.com/commonsguy/cw-omnibus/tree/f2ffeb687d002f4a41b52a6ef5bb2580eb6a4ed6/Selection
# The four density variants of ic_launcher.png are common to these projects.
IMAGES = {p: v for p, v in commons["FILES"].items() if p.startswith("res/drawable-")}
PROJECTS = {
    "Extras": {
        "AndroidManifest.xml": (880,
            "ef867b6f0f5f3d13a6786e8a790edc65591106fe3bb10ad88a6ad18f63a178cc"),
        "java/com/commonsware/android/extra/ExtrasDemoActivity.java": (1251,
            "7654a8c2e23e89736750616f134b5554894e7628751f21815a5b9f7f8625f63f"),
        "java/com/commonsware/android/extra/OtherActivity.java": (1190,
            "016a1918dd6aca2ee04de59f6527808ea886401b62b01c59b9e87cc98bd32ab2"),
        "res/layout/main.xml": (413,
            "7412b6c4601f6d47088540bedd1ebcc6624848bf79ee85ca153dc64ff5b31b7e"),
        "res/layout/other.xml": (408,
            "a92fbdd2a9b9c5e6be6f5faeca631d0f408aa233b31454b38f0b6fad08693920"),
        "res/values/strings.xml": (230,
            "ba879bef0d0735f9ca77c0227bfa64c2d3ff9092ac28304ae42f62027109da39"),
    },
    "ToggleButton": {
        "java/com/commonsware/android/toggle/ToggleButtonDemo.java": (970,
            "276af3ab83f446d9f282693100ba854a7cace571b23b918a15b85132dbaff7f6"),
        "AndroidManifest.xml": (777,
            "e9de8145a6399fa9181e3fabc8f97fdb00878c9548136a34c115b074b6916bb3"),
        "res/layout/main.xml": (224,
            "6dc472552a5b85fa846e3a113961cd035b1164497dd87e0755ce58ed5288e676"),
        "res/values/strings.xml": (116,
            "98fcddf841a7705a3a8e070c1c31654b673b879d53bcdc4fcab71ff6a458e008"),
    },
    "RadioButton": {
        "java/com/commonsware/android/basic/RadioButtonDemo.java": (967,
            "126c129151f85f7a923272e9fe962b30d553d0f0b625793b92ec2bbe16efdecc"),
        "AndroidManifest.xml": (738,
            "839d7a90b8d492fc85c180674713aed9bbbdce6a0a034980efa4f5a99fcba04c"),
        "res/layout/main.xml": (739,
            "ad869c24865f5823c890585b319c480f365a87dd9010ba9b38a6d2249f8938bc"),
        "res/values/strings.xml": (232,
            "da0366b60868471f326223ccf7d450dbaaa2e744aaf1ae3cffd466be2b437c62"),
    },
    "SeekBar": {
        "AndroidManifest.xml": (765,
            "d1e0dcc1b5e3419872d6d889eec7d61262bab5396ed189dd17fe927dde9a2b07"),
        "java/com/commonsware/android/wc/seekbar/MainActivity.java": (1681,
            "87cf04eb8f9a746bcde6b1db4fb94fb4a2749cb09b760bbb1c0be9a459c0841b"),
        "res/values/strings.xml": (209,
            "dc50be200d005fb72c37fe0743a9b8365b1743c90c107ff87a84008ee52eaad4"),
        "res/layout/activity_main.xml": (767,
            "b7cbe434fe4a4b371cd214f22a09f1ec4b3b21468f0a690377867b85a0e56215"),
    },
    "AutoComplete": {
        "AndroidManifest.xml": (718,
            "dff6f5fe0128e7a56286b735327c05778993d2fc3d5b1484c4d425ca99cd2c7f"),
        "java/com/commonsware/android/auto/AutoCompleteDemo.java": (2334,
            "1ee1ec41f1fcb867fd9a05cddc441fc4781c2e77e2a43a40d9b7b2f1f2eed127"),
        "res/layout/main.xml": (548,
            "3d8cf702d92862dd1ad24ccc19e866652ea9ce559763fe793ca77beca876b3c4"),
        "res/values/strings.xml": (115,
            "2402c3a726c412bb4595fc2328866537bb362309eb4b3be066e0acc2e9ea35f2"),
    },
    "Checklist": {
        "AndroidManifest.xml": (721,
            "10cc164c94207fd7086f71af7137fcb9e36e55acdf215851b6634ae4ca6c831a"),
        "java/com/commonsware/android/checklist/ChecklistDemo.java": (1510,
            "7536ea0fb49a04e96a0dd6c52c91412c92a6c776f12167767da3eec5f44b55b7"),
        "res/layout/main.xml": (295,
            "7fcb223d4660b9136b93ad2e840087dd731096f765a6941db293a5f277c2a03d"),
        "res/values/strings.xml": (113,
            "e99fc9c511aff63df33d83b25b96596082b7588b18c5330aebdb35a9692eb1f5"),
    },
    "Grid": {
        "AndroidManifest.xml": (702,
            "9eedc3202b8d3e64767ebf06d6d9c3d35dcadb2ecaa5e65c129f93d50a98040c"),
        "java/com/commonsware/android/grid/GridDemo.java": (1971,
            "fbe0416abc0e16e8396c685ba20dd0e386095db3af4e09886248617ad492d84e"),
        "res/layout/cell.xml": (216,
            "51b79c4d9302b0d1ce7f8a3c44fb05fc8966df2488980a3f8decc27146af5111"),
        "res/layout/main.xml": (711,
            "cda0a4e20ec8c408d691664acc1fe08a4d422bdd1c149e1d142468ecbe9a92b2"),
        "res/values/strings.xml": (107,
            "179cded7c6f3bff7dbfec96470a43bdcd882b8cbcef13de4cf509e6b066d8fd1"),
    },
    "Spinner": {
        "AndroidManifest.xml": (714,
            "1185067323fb85494d9f3b6b71974de2856563ca025ede0c557a9a9fb2275943"),
        "java/com/commonsware/android/selection/SpinnerDemo.java": (2264,
            "f1ef1b841f5a16e0ccfdec24de068f1d52ad7fdf1918e84d7d43530b3ab2aef3"),
        "res/layout/main.xml": (499,
            "5faf7650b5e0f194afbf6caf38a2f16fcbe11890826326d6d805f0661a79d10b"),
        "res/values/strings.xml": (110,
            "20bf837e0b6c16c45efe2484dd11de1030e4c5895075bc8642cc05e89d46aadd"),
    },
}
PACKAGES = {
    "Extras": "extra",
    "ToggleButton": "toggle",
    "RadioButton": "basic",
    "SeekBar": "wc.seekbar",
    "AutoComplete": "auto",
    "Checklist": "checklist",
    "Grid": "grid",
    "Spinner": "selection",
}
HEADER = (43, 128, 250, 176)


def auto_complete(phone, initial):
    # The app declares completionThreshold=3. Its own DEX TextWatcher
    # mirrors each edit to the first TextView. No host key injection.
    tap(phone, 215, 208)
    keyboard = (20, 763, 455, 962)
    phone.frame("keyboard", lambda f: fraction(f, initial, keyboard) > 0.14)
    tap(phone, 447, 835)  # L
    tap(phone, 403, 775)  # O
    partial = phone.frame("partial", lambda f: contrast(f, HEADER) > 20
                          and contrast(f, (65, 244, 245, 288)) < 6)
    tap(phone, 169, 775)  # R
    suggestion = phone.frame("suggestion", lambda f: contrast(f, (53, 244, 245, 288)) > 62
                             and fraction(f, partial, HEADER, 40) > 0.002)
    tap(phone, 175, 268, 2)
    phone.frame("completed", lambda f: fraction(f, suggestion, keyboard) > 0.14
                and fraction(f, suggestion, HEADER, 50) > 0.008
                and contrast(f, (53, 244, 245, 288)) < 6)


def spinner(phone, initial):
    # The initial onItemSelected call supplies lorem to both controls.
    require(contrast(initial, HEADER) > 55, "missing initial selection")
    tap(phone, 232, 208, 2)
    choices = phone.frame("choices", lambda f: contrast(f, (44, 230, 393, 800)) > 600
                          and fraction(f, initial, (42, 240, 423, 901), 20) > 0.06)
    tap(phone, 183, 286, 2)
    changed = phone.frame("selected", lambda f: fraction(f, choices, (40, 270, 424, 901), 20) > 0.06
                          and fraction(f, initial, HEADER, 36) > 0.014
                          and fraction(f, initial, (52, 180, 265, 233), 36) > 0.014)
    tap(phone, 232, 208, 2)
    phone.frame("reopened", lambda f: fraction(f, choices, (385, 216, 436, 319), 50) > 0.01)
    tap(phone, 36, 90, 2)
    phone.frame("dismissed", lambda f: fraction(f, changed, (40, 130, 425, 827), 35) < 0.005)


def checklist(phone, initial):
    first, second = (383, 133, 432, 176), (383, 187, 432, 231)
    tap(phone, 170, 155, 2)
    one = phone.frame("first", lambda f: fraction(f, initial, first, 44) > 0.018)
    tap(phone, 170, 209, 2)
    both = phone.frame("both", lambda f: fraction(f, initial, second, 44) > 0.018
                       and fraction(f, one, first, 44) < 0.007)
    tap(phone, 170, 155, 2)
    remaining = phone.frame("second", lambda f: fraction(f, initial, first, 44) < 0.007
                            and fraction(f, both, second, 44) < 0.007)
    phone.swipe(194, 821, 194, 180)
    phone.settle(2)
    phone.frame("last", lambda f: fraction(f, remaining, (44, 154, 354, 856), 45) > 0.011)
    phone.swipe(191, 199, 191, 845)
    phone.settle(2)
    phone.frame("returned", lambda f: fraction(f, remaining, (45, 149, 430, 819), 44) < 0.006)


def grid(phone, initial):
    tap(phone, 117, 185, 2)
    first = phone.frame("first", lambda f: contrast(f, HEADER) > 55
                        and fraction(f, initial, HEADER, 30) > 0.01)
    tap(phone, 364, 185, 2)
    third = phone.frame("third", lambda f: fraction(f, first, HEADER, 35) > 0.01)
    tap(phone, 222, 278, 2)
    phone.frame("next-row", lambda f: fraction(f, third, HEADER, 35) > 0.01
                and fraction(f, first, HEADER, 35) > 0.01)


def seekbar(phone, initial):
    # The app's onProgressChanged updates its own left-hand TextView.
    # The thumb and the numeric label are tested independently.
    label, track = (41, 505, 86, 559), (105, 514, 415, 550)
    tap(phone, 267, 531, 2)
    middle = phone.frame("middle", lambda f: fraction(f, initial, label, 38) > 0.015
                         and fraction(f, initial, track, 35) > 0.055)
    phone.swipe(270, 531, 415, 531)
    phone.settle(2)
    upper = phone.frame("upper", lambda f: fraction(f, middle, label, 38) > 0.012
                        and fraction(f, middle, track, 35) > 0.04)
    phone.swipe(389, 531, 98, 531)
    phone.settle(2)
    phone.frame("lower", lambda f: fraction(f, upper, label, 38) > 0.012
                and fraction(f, upper, track, 35) > 0.09)


def radio(phone, initial):
    top, bottom = (39, 449, 75, 495), (39, 562, 75, 611)
    tap(phone, 179, 473, 2)
    first = phone.frame("first", lambda f: fraction(f, initial, top, 44) > 0.035)
    tap(phone, 181, 586, 2)
    third = phone.frame("third", lambda f: fraction(f, first, bottom, 44) > 0.035
                        and fraction(f, initial, top, 44) < 0.012)
    tap(phone, 181, 586, 2)
    phone.frame("unchanged", lambda f: fraction(f, third, bottom, 44) < 0.012)


def toggle(phone, initial):
    label, control = (44, 503, 138, 554), (377, 503, 442, 554)
    tap(phone, 126, 530, 2)
    active = phone.frame("on", lambda f: fraction(f, initial, control, 42) > 0.13
                         and fraction(f, initial, label, 42) > 0.01)
    tap(phone, 406, 530, 2)
    phone.frame("off", lambda f: fraction(f, active, label, 42) > 0.01
                and fraction(f, initial, control, 42) < 0.02)


def extras(phone, initial):
    # The first view declares android:onClick in XML. That method creates
    # the Intent, passes a string and starts the APK's other real Activity.
    center = (47, 485, 431, 571)

    def text_pixels(frame):
        # The second screen has an explicit red foreground. Count color
        # contrast across all RGB channels, including legibility adjustments.
        n = 0
        for y in range(501, 555):
            start = 3 * (480 * y + 38)
            for x in range(9, 292):
                i = start + x * 3
                n += sum(abs(frame[i + c] - frame[start + c]) for c in range(3)) > 150
        return n

    require(contrast(initial, center) > 110, "initial action has no text")
    tap(phone, 217, 529, 2)
    child = phone.frame("other", lambda f: fraction(f, initial, center, 30) > 0.06
                        and text_pixels(f) > 120)
    tap(phone, 36, 90, 2)
    first = phone.frame("returned", lambda f: fraction(f, initial, center, 35) < 0.01)
    tap(phone, 265, 529, 2)
    phone.frame("again", lambda f: fraction(f, first, center, 30) > 0.06
                and fraction(f, child, center, 35) < 0.01)


SCENARIOS = {
    "Extras": extras,
    "RadioButton": radio, "ToggleButton": toggle,
    "AutoComplete": auto_complete, "Checklist": checklist, "Grid": grid,
    "Spinner": spinner, "SeekBar": seekbar,
}


def run(args, folder, apk):
    saved = "/home/user/Android/com.commonsware.android." + PACKAGES[args.demo] + ".apk"

    def exercise(phone, read, wait, expected):
        require(read(SOURCE) == expected, "source changed")
        review = android["review"](phone, False)
        require(read(saved) is None, "installation occurred before confirmation")
        tap(phone, 340, 944, 2)
        wait()
        ready = phone.frame("installed", lambda f: fraction(f, review, android["SHEET"], 35) > 0.022)
        require(read(saved) == expected, "installed bytes differ")
        tap(phone, 340, 944, 2)
        initial = phone.frame("start", lambda f: fraction(f, ready, android["SHEET"]) > 0.07)
        SCENARIOS[args.demo](phone, initial)
        require(read(SOURCE) == read(saved) == expected, "application bytes changed")

    release["check"](args, folder, apk, name="commons", runner=exercise, source=SOURCE, saved=saved)
    print(("ARM64" if args.arm else "X86_64") + "_APK_" + args.demo.upper() + "_PASS")


if __name__ == "__main__":
    parser = release["arguments"](__doc__)
    parser.add_argument("--demo", choices=PROJECTS, required=True)
    parser.add_argument("--source", type=Path, help="local app/src/main directory for the chosen demo")
    parser.add_argument("--tools", required=True, type=Path, help="Android SDK directory from docs/apk.md")
    parser.add_argument("--resources", type=Path,
                        help="android-all.jar platform resources (required for SeekBar)")
    args = release["parse"](parser)
    if args.demo == "SeekBar" and not args.resources:
        parser.error("SeekBar requires --resources for its Android Material theme")
    if bool(args.source) == bool(args.download):
        parser.error("use either --source or --download")
    with tempfile.TemporaryDirectory(prefix="orbita-adapters-") as tmp:
        folder = Path(tmp).resolve()
        group = {"Extras": "Activities", "SeekBar": "WidgetCatalog", "RadioButton": "Basic",
                 "ToggleButton": "Basic"}.get(args.demo, "Selection")
        url = commons["ROOT"].replace("/Selection/List/", f"/{group}/{args.demo}/")
        apk = commons["build"](args, folder, files={**PROJECTS[args.demo], **IMAGES},
                               url=url, resources=args.resources)
        if not args.verify_only:
            run(args, folder, apk)
