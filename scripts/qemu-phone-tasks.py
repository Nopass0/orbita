#!/usr/bin/env python3
"""Exercise the native phone app switcher on a fresh 480x1040 QEMU guest."""
from pathlib import Path
import runpy

import gui_fixture

mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
fraction = mobile["fraction"]
grid = mobile["GRID"]
# Stock style, 50 and 54 px reserved for the clock and Home indicator.
APP = (0, 50, 480, 986)
CARD = (70, 186, 410, 850)


def signature(frame, bounds):
    """Compare spatial color blocks independently of thumbnail resampling."""
    left, top, right, bottom = bounds
    samples = []
    for y in range(36):
        for x in range(18):
            points = []
            for dy in (1, 3, 5):
                py = top + (bottom - top) * (6*y + dy) // (36*6)
                for dx in (1, 3, 5):
                    px = left + (right - left) * (6*x + dx) // (18*6)
                    points.append((py * 480 + px) * 3)
            for channel in range(3):
                samples.append(sum(frame[p+channel] for p in points) // len(points))
    return samples


def distance(a, b):
    return sum(abs(x-y) for x, y in zip(a, b)) / len(a)


def exercise(qmp, out, root, _verifier):
    phone = mobile["Phone"](qmp, out, root)
    phone.settle(2)
    home = phone.frame("home", lambda f: mobile["contrast"](f, mobile["CLOCK"]) >= 70)
    refs = {}

    def launch(name, x, y):
        phone.tap(x, y)
        phone.settle(3)
        image = phone.frame(name, lambda f: fraction(f, home, grid) > .45)
        sample = signature(image, APP)
        if any(distance(sample, other) < 3.5 for other in refs.values()):
            raise RuntimeError("expected distinct app screens")
        refs[name] = sample
        return image

    def home_again(name):
        phone.swipe(236, 1035, 237, 650)
        phone.frame("home-" + name, lambda f: fraction(f, home, grid) < .025)

    def check_card(name, expected):
        # A foreground shot alone, an app icon or an unchanged list can't
        # satisfy both the card shape and this three-way content comparison.
        scores = {}

        def matches(f):
            sample = signature(f, CARD)
            for key, reference in refs.items():
                scores[key] = round(distance(sample, reference), 2)
            return (scores[expected] < 14
                    and scores[expected] + 1 < min(v for k, v in scores.items() if k != expected)
                    and fraction(f, home, (67, 166, 380, 231)) > .3)

        phone.settle(2)
        try:
            return phone.frame(name, matches)
        finally:
            print(f"{name} mean RGB error vs original app {scores}", flush=True)

    def slide(name, start, end, previous):
        phone.move(start, 526)
        phone.button(True)
        phone.settle()
        phone.move((start+end)//2, 527)
        phone.settle()
        phone.frame(name, lambda f: fraction(f, previous, (46, 141, 421, 791), 25) > .09)
        phone.move(end, 527)
        phone.settle()
        phone.button(False)

    browser = launch("browser", 74, 337)
    home_again("browser")
    launch("calculator", 74, 475)
    home_again("calculator")
    about = launch("about", 398, 905)
    phone.move(241, 1026)
    phone.button(True)
    phone.move(240, 698)
    phone.settle(2)
    phone.frame("lift", lambda f: fraction(f, about, (18, 819, 462, 987)) > .35)
    phone.button(False)
    front = check_card("cards-front", "about")
    slide("cards-between", 92, 383, front)
    middle = check_card("cards-middle", "calculator")
    phone.move(228, 598)
    phone.button(True)
    phone.settle()
    phone.move(231, 310)
    phone.settle()
    phone.frame("cards-toss", lambda f: fraction(f, middle, (77, 658, 399, 840)) > .38)
    phone.button(False)
    remaining = check_card("cards-remaining", "browser")
    slide("cards-back", 379, 96, remaining)
    other = check_card("cards-about", "about")
    # A second traverse must now go directly to Browser, not Calculator.
    slide("cards-forward", 92, 382, other)
    check_card("cards-browser", "browser")
    phone.tap(245, 545)
    phone.settle(3)
    phone.frame("browser-resumed", lambda f: fraction(f, browser, (17, 97, 463, 823), 38) < .05)
    mobile["verify_boot"](phone.log.read_text(errors="replace"))
    print("PHONE_RECENTS_PASS", flush=True)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.set_defaults(efi=Path("target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    gui_fixture.run(parser.parse_args(), exercise, portrait=True)
