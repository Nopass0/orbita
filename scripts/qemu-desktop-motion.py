#!/usr/bin/env python3
"""Check animation pace in the built-in Russian Settings on a stock 1920x1080 GOP desktop."""
from functools import partial
import re

from gui_fixture import actions, arguments, changed, gui, move_pointer, run


# First 900x600 window at (450, 200), stock appearance page at maximum scroll.
PACE_X = {"calm": 1040, "standard": 1118, "fast": 1196}
SWITCH_X, ROW_Y = 1274, 575
WINDOW = (500, 255, 1300, 750)
ROW = (992, 555, 1300, 595)


def intensity(frame, x, y, w, h):
    width, _, rgb = frame
    return sum(sum(rgb[i:i + 3*w]) for line in range(y, y+h)
               for i in [3 * (line * width + x)]) / (3*w*h)


def controls(frame, pace, enabled):
    # Sample the fill above each label, away from the rounded corners.
    fill = {name: intensity(frame, x-22, ROW_Y-13, 44, 5) for name, x in PACE_X.items()}
    if fill[pace] < max(level for name, level in fill.items() if name != pace) + 16:
        return False
    width, _, rgb = frame
    for x in PACE_X.values():
        # Bright lettering must still be present in all three cells.
        if sum(rgb[3 * (y * width + col) + 1] > 145
               for y in range(ROW_Y-8, ROW_Y+8) for col in range(x-34, x+34)) < 30:
            return False
    left, right = (intensity(frame, SWITCH_X + dx - 3, ROW_Y-3, 6, 6) for dx in (-12, 12))
    return (right - left if enabled else left - right) > 75


def transition(before, after, old, new):
    # A pace change must move the highlight between exactly two cells.
    # A toggle must leave the entire choice in place, including when off.
    for name, x in PACE_X.items():
        delta = changed(before, after, (x-27, ROW_Y-13, x+27, ROW_Y+13))
        if (name == old) != (name == new):
            if delta < .65:
                return False
        elif delta > .04:
            return False
    delta = changed(before, after, (SWITCH_X-22, ROW_Y-13, SWITCH_X+22, ROW_Y+13))
    return delta > .30 if old == new else delta < .04


def exercise(qmp, out, root, verifier, *, cold=False):
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 180)
    prefix = "reboot-" if cold else ""
    key, command, capture, persisted = actions(qmp, out, root, verifier, "motion")

    def frame(name, accept):
        # Each capture waits for two guest reports, even under slow TCG.
        for _ in range(5):
            shot = capture(prefix + name)
            if accept(shot):
                return shot
        raise AssertionError(f"{prefix}{name}: unexpected desktop pixels")

    def click(x, y, button="left"):
        move_pointer(qmp, x, y)
        for down in (True, False):
            qmp.call("input-send-event", events=[
                dict(type="btn", data=dict(button=button, down=down))])
            gui["wait_for_gui_cycles"](serial, 1)
        # Neither the cursor nor the pressure highlight belongs in the samples.
        move_pointer(qmp, 1510, 860)

    def open_appearance(label):
        offset = serial.stat().st_size
        # Desktop menu → «Обои и оформление» directly opens AppKind::Settings.
        # Launching the preferences package would exercise a different UI.
        click(1430, 330, "right")
        click(1540, 471)  # 6 px inset, three 36 px rows, 9 px rule, half a row
        frame(label + "appearance", lambda f: changed(home, f, WINDOW) > .45)
        tail = serial.read_bytes()[offset:]
        opened = re.findall(rb"desktop: builtin settings opened section=appearance window=([1-9]\d*)", tail)
        if len(opened) != 1 or b"desktop: workspace preferences " in tail:
            raise AssertionError("expected one new built-in Appearance window")
        # Ui::scroll centres the thumb on a track click and clamps at the end.
        click(1319, 776)
        return opened[0]

    move_pointer(qmp, 1510, 860)
    home = gui["desktop_baseline"](capture, prefix + "desktop", timeout=65)
    log = serial.read_text(errors="replace")
    for marker in ("pointer = virtio-tablet", "boots=2 " if cold else "boots=1 "):
        if marker not in log:
            raise RuntimeError(f"missing guest marker: {marker}")
    first = open_appearance("")
    if cold:
        if "desktop profile restored" not in log:
            raise AssertionError("desktop profile was not restored")
        saved = gui["read_ppm"](out / "motion-on-calm.ppm")
        frame("calm", lambda f: controls(f, "calm", True) and changed(saved, f, ROW) < .025)
    else:
        previous = frame("default", lambda f: controls(f, "standard", True))
        old = "standard"
        for name, pace, enabled in (
            ("calm", "calm", True),
            ("standard", "standard", True),
            ("fast", "fast", True),
            ("off-fast", "fast", False),
            ("off-calm", "calm", False),
            ("on-calm", "calm", True),
        ):
            click(SWITCH_X if pace == old else PACE_X[pace], ROW_Y)
            previous = frame(name, lambda f: controls(f, pace, enabled)
                             and transition(previous, f, old, pace))
            old = pace

        key("ctrl", "w")
        frame("closed", lambda f: changed(home, f, WINDOW) < .025)
        if open_appearance("return-") == first:
            raise AssertionError("Settings window was not recreated")
        frame("return-calm", lambda f: controls(f, "calm", True) and changed(previous, f, ROW) < .025)

        # Read back the UI choices with the real shell. The fixture checks
        # the exact redirected bytes on the disposable OrbitaFS disk.
        key("ctrl", "w")
        frame("closed-again", lambda f: changed(home, f, WINDOW) < .025)
        key("ctrl", "alt", "t")
        gui["wait_for_gui_cycles"](serial, 2)
        for setting, expected in (("lang", b"ru"), ("anim", b"on"), ("motion", b"calm")):
            command(f"prefs {setting} > {setting}")
            persisted(setting, expected)
        command("prefs motion")
        capture("terminal")
        key("alt", "f4")
        frame("desktop-again", lambda f: changed(home, f, WINDOW) < .025)

    log = serial.read_text(errors="replace")
    if log.count("UEFI entry reached") != 1 or any(tag in log for tag in gui["GUEST_FAILURES"]):
        raise RuntimeError("guest rebooted or failed")


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--reboot", action="store_true", help="also check Calm after a cold boot on the same disk")
    args = parser.parse_args()
    run(args, exercise, reboot=partial(exercise, cold=True) if args.reboot else None)
    print("DESKTOP_MOTION_PASS", flush=True)
