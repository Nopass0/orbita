"""Separate QMP observations for the optional Telegram short-click trial."""
from statistics import median
import time

import elf_telegram as tg
import frame_timing as timing
import telegram_short_view as view


MS = 1_000_000
GESTURES = ("run", "start", "settings")
PAIRS = ("run_release_to_welcome", "start_release_to_form", "settings_release_to_sheet")
EVENTS = (*PAIRS, *(key + "_confirmed" for key in PAIRS),
          "start_release_to_navigation", "move_to_settings_cursor")


def config(click_ms, hover_ms, stable_ms):
    limits = ((40, click_ms, 100), (10, hover_ms, 150), (60, stable_ms, 250))
    if any(type(n) is not int or not low <= n <= high for low, n, high in limits):
        raise ValueError("invalid short-click settings")
    return dict(click_ms=click_ms, hover_ms=hover_ms, stable_ms=stable_ms)


class Probe:
    def __init__(self, qmp, out, capture, current, settings):
        self.qmp, self.out, self.capture, self.current = qmp, out, capture, current
        self.settings = config(**settings)
        self.observed, self.events = {}, {}
        self.stage, self.shots = "run", 0

    def click(self, name, target=None, guard=None):
        self.stage = name
        if target is not None:
            tg.move(self.qmp, *target)
            time.sleep(self.settings["hover_ms"] / 1000)
        if guard:
            guard(self.current())
        duration = self.settings["click_ms"]

        def button(down):
            self.qmp.call("input-send-event", events=[
                dict(type="btn", data=dict(button="left", down=down))])

        press = time.monotonic_ns()
        button(True)
        try:
            # Never capture, poll serial or inspect pixels while holding.
            time.sleep(duration / 1000)
        finally:
            release = time.monotonic_ns()
            button(False)
        self.observed[name + "_hold"] = release - press
        if not duration * MS <= release - press <= (duration + 25) * MS:
            raise TimeoutError("short gesture outside timing tolerance")
        return release

    def path(self, label):
        return self.out / f"short-{label}.ppm"

    def sample(self):
        self.current()
        self.shots += 1
        label = "probe-" + str(self.shots % 2)
        frame, stamp = self.capture(label, settle=False, timed=True)
        return frame, stamp, self.path(label)

    def accept(self, name, origin, previous, stamp):
        self.events[name] = timing.bounds(origin, previous, stamp)
        self.observed[name] = stamp.finish - origin

    def observe(self, name, origin, detect, *, seed=None, confirm=False):
        """Return only a continuous run of matching observations.

        Keep the first candidate separate from the confirming sample. A
        changed signature resets the pair but cannot establish absence.
        """
        self.stage = name
        prior = candidate = None
        wait = self.settings["stable_ms"] * MS
        deadline = time.monotonic_ns() + 12_000 * MS
        while time.monotonic_ns() < deadline:
            frame, stamp, path = seed or self.sample()
            seed = None
            value = detect(frame)
            if not value:
                prior, candidate = stamp, None
                continue
            if not confirm:
                self.accept(name, origin, prior, stamp)
                return frame, stamp, path.rename(self.path(name)), value
            if candidate is None or candidate[0] != value:
                # The first navigation and form may be in the same frame.
                if path == self.path("start_release_to_navigation"):
                    self.path(name).write_bytes(path.read_bytes())
                else:
                    path.replace(self.path(name))
                candidate = value, stamp
                continue
            first = candidate[1]
            if stamp.start - first.finish >= wait:
                self.accept(name, origin, prior, first)
                self.accept(name + "_confirmed", origin, None, stamp)
                return frame, stamp, path.rename(self.path(name + "_confirmed")), value
        raise TimeoutError(f"missing observation: {name}")

    def run(self, target, cold, window):
        release = self.click("run", target, cold)
        self.stage = "window"
        while window not in self.current():
            if time.monotonic_ns() - release > 90_000 * MS:
                raise TimeoutError("no native window")
            time.sleep(.005)
        opened = time.monotonic_ns()
        self.observed["run_release_to_window_log"] = opened - release

        def welcome(frame):
            button = tg.welcome_button(frame)
            box = view.surface(frame, button)
            if box and not view.navigation(frame, box):
                return button, box
            return None

        ready, _, _, (button, box) = self.observe(PAIRS[0], release, welcome, confirm=True)
        release = self.click("start", button[:2])
        nav = self.observe("start_release_to_navigation", release,
                           lambda frame: view.navigation(frame, box))
        form, _, _, anchor = self.observe(PAIRS[1], release, lambda f: view.form(f, box),
                                          seed=nav[:3], confirm=True)
        moved = time.monotonic_ns()
        tg.move(self.qmp, *anchor[0])
        self.observe("move_to_settings_cursor", moved,
                     lambda f: view.cursor(form, f, box, anchor))
        # One short click, already over the verified control. No retry or
        # fallback coordinate. Never click within the settings sheet.
        release = self.click("settings")
        self.observe(PAIRS[2], release, lambda f: view.panel(f, box), confirm=True)
        self.stage = "receipts"
        return tg.transition(ready, form, button)

    def report(self):
        row = dict(settings=self.settings, stage=self.stage, screenshots=self.shots,
                   host_observed_ns=self.observed)
        timing.add(row, self.events)
        return row


def check(row):
    settings = config(**row["settings"])
    scalar = row["host_observed_ns"]
    holds = {name + "_hold" for name in GESTURES}
    if (row["stage"] != "receipts" or type(row["screenshots"]) is not int
            or row["screenshots"] < len(EVENTS) - 1
            or set(scalar) != {*EVENTS, *holds, "run_release_to_window_log"}
            or any(type(n) is not int or not 0 < n < 1 << 63 for n in scalar.values())
            or any(not settings["click_ms"] * MS <= scalar[k] <= (settings["click_ms"] + 25) * MS
                   for k in holds)):
        raise ValueError("incomplete short input report")
    events = timing.checked(row, EVENTS)
    if events is None:
        raise ValueError("missing QMP sampling bounds")
    timing.after(events[PAIRS[0]], scalar["run_release_to_window_log"])
    if scalar["start_release_to_navigation"] > scalar[PAIRS[1]]:
        raise ValueError("form preceded navigation")
    for name in PAIRS:
        if events[name + "_confirmed"]["accepted_start_ns"] - scalar[name] < settings["stable_ms"] * MS:
            raise ValueError("insufficient confirmation interval")
    return scalar


def spread(rows):
    """No outlier trimming. Keep ordered raw values and their original units."""
    result = {}
    for key in rows[0]:
        samples = [row[key] for row in rows]
        middle = median(samples)
        result[key] = dict(samples=samples, minimum=min(samples), median=middle, maximum=max(samples),
                           mad=median(abs(n - middle) for n in samples))
    return result
