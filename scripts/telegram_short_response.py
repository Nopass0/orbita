"""Optional two-gesture measurements. Keep guest and host clocks disjoint."""
import re

import elf_telegram as tg
import frame_timing as timing
import telegram_short_input as short
import telegram_short_view as view

KEY = "input_response"
TAG = "usb-input:"
ACTIONS = ("start", "settings")
EARLY = ("start_release_to_banner_clear", "settings_release_to_dimming")
FIELDS = ("at_press", "at_release", "first_commit", "accepted_commit",
          "release_read_ns", "release_commit_ns", "release_accepted_ns", "possible_animation")
RECORD = " ".join(name + r"=([1-9][0-9]{0,19})" for name in FIELDS)


def guests(first, second, after, pid):
    """Bind each receipt to its window and the corresponding click interval."""
    opened = f"desktop: native window opened wayland pid={pid} "
    if (type(pid) is not int or not 0 < pid < 2**32 or opened not in first or TAG in first
            or not second.startswith(first) or not after.startswith(second) or after.count(TAG) != 2):
        raise ValueError("input preceded its original window")
    samples = {}
    for i, (name, begin, end) in enumerate(zip(ACTIONS, (first, second), (second, after)), 1):
        pattern = rf"^{TAG} pid={pid} release={i} " + RECORD + r"\r?\n"
        hit = re.search(pattern, after, re.M)
        if not hit or not len(begin) <= hit.start() < hit.end() <= len(end):
            raise ValueError("missing or mismatched gesture receipt")
        samples[name] = dict(zip(FIELDS, map(int, hit.groups()), strict=True))
    return check_guests(samples)


def turns(first, second, after, pid):
    """Optional scheduler evidence strictly inside the two verified gesture intervals."""
    tag = "button-turn:"
    if tag in first or not second.startswith(first) or not after.startswith(second):
        raise ValueError("button poll preceded its gesture")
    number = r"(0|[1-9][0-9]{0,19})"
    pattern = re.compile(rf"{tag} pid={pid} down=([01]) to_poll_us={number} poll_us={number}\r?\n")
    events = {}
    for action, begin, end in zip(ACTIONS, (first, second), (second, after), strict=True):
        edges = events[action] = {}
        for line in end[len(begin):].splitlines(keepends=True):
            if tag not in line:
                continue
            match = pattern.fullmatch(line)
            if not match:
                raise ValueError("malformed or foreign button poll")
            down, wait, duration = map(int, match.groups())
            key = "press" if down else "release"
            if key in edges or "release" in edges or max(wait, duration) >= 2**64:
                raise ValueError("invalid button poll order or time")
            edges[key] = dict(to_poll_us=wait, poll_us=duration)
    if after.count(tag) != sum(map(len, events.values())):
        raise ValueError("button poll spans a gesture boundary")
    return events


def check_guests(samples):
    if type(samples) is not dict or set(samples) != set(ACTIONS):
        raise ValueError("missing input receipt")
    latest = 0
    for name in ACTIONS:
        row = samples[name]
        if (type(row) is not dict or set(row) != set(FIELDS)
                or any(type(n) is not int or not 0 < n < 2**64 for n in row.values())
                or row["possible_animation"] != 1
                or not latest <= row["at_press"] <= row["at_release"]
                < row["first_commit"] <= row["accepted_commit"]
                or not row["release_read_ns"] <= row["release_commit_ns"] <= row["release_accepted_ns"]):
            raise ValueError("out-of-order or incomplete input receipt")
        latest = row["accepted_commit"]
    return samples


def changed(name, before, frame, box):
    """Require a paired change in blank flanks, clear of controls and logo.

    The Start banner recedes, exposing white. The settings overlay darkens
    both sides. A cursor or changes to a single region cannot count.
    """
    if not (box and view.valid(before) and view.valid(frame)) or name not in ACTIONS:
        return False
    rows = (144, 152, 160, 168) if name == "start" else (104, 180, 232, 285)
    for side in (-1, 1):
        hits = 0
        for dy in rows:
            for dx in (240, 248, 256, 264, 272, 280):
                x, y = box.x + side*dx, box.top + dy
                old, new = view.pixel(before, x, y), view.pixel(frame, x, y)
                if name == "start":
                    hits += old[2] > old[0] + 65 and old[2] > 160 and min(new) >= 235
                else:
                    hits += (min(old) >= 245 and 85 <= min(new) <= max(new) <= 235
                             and max(new) - min(new) <= 8)
        if hits < 18:
            return False
    return True


class Probe(short.Probe):
    """Observe the ordinary samples without holding the button or extra polling."""

    action = None

    def click(self, name, *args, **kwargs):
        if name == "start":
            self.first = self.current()
            self.intervals, self.frames = {}, {}
        elif name == "settings":
            self.second = self.current()
        return super().click(name, *args, **kwargs)

    def sample(self):
        frame, stamp, path = super().sample()
        if self.action:
            if not changed(self.action, self.reference, frame, self.box):
                self.prior, self.candidate = (stamp, frame), None
            elif self.candidate is None:
                self.candidate = (stamp, frame)
        return frame, stamp, path

    def observe(self, name, origin, detect, **kwargs):
        if name in ("start_release_to_navigation", short.PAIRS[2]):
            self.action = "start" if name == "start_release_to_navigation" else "settings"
            self.prior = self.candidate = None
        result = super().observe(name, origin, detect, **kwargs)
        if name == short.PAIRS[0]:
            self.reference, self.box = result[0], result[3][1]
        elif name == "move_to_settings_cursor":
            self.reference = result[0]
        elif name in short.PAIRS[1:]:
            if not self.candidate:
                raise ValueError("no sustained visual change in both protected areas")
            key = EARLY[ACTIONS.index(self.action)]
            stamp, self.frames[key] = self.candidate
            self.intervals[key] = timing.bounds(origin, self.prior and self.prior[0], stamp)
            if self.prior:
                self.frames[key + "_prior"] = self.prior[1]
            self.action = self.prior = self.candidate = None
        return result

    def response(self, after, pid):
        result = dict(guest=guests(self.first, self.second, after, pid),
                      host_observed_ns={k: v["upper_ns"] for k, v in self.intervals.items()})
        timing.add(result, self.intervals)
        # Retain the original sampled RGB for offline verification only.
        # No extra capture or file copy between the two measured clicks.
        for name, (width, height, rgb) in self.frames.items():
            with self.path(name).open("xb") as out:
                out.write(f"P6\n{width} {height}\n255\n".encode("ascii"))
                out.write(rgb)
        return result


def check(row):
    sample = row[KEY]
    if type(sample) is not dict or set(sample) != {"guest", "host_observed_ns", timing.KEY}:
        raise ValueError("unexpected input proof fields")
    guest = check_guests(sample["guest"])
    values = sample["host_observed_ns"]
    if type(values) is not dict or set(values) != set(EARLY) or not timing.checked(sample, EARLY):
        raise ValueError("missing protected area observations")
    for key, destination in zip(EARLY, short.PAIRS[1:], strict=True):
        if values[key] > row["host_observed_ns"][destination]:
            raise ValueError("first area change follows the complete control")
    return guest, values


def verify_images(sample, read):
    """Repeat the visual checks before export. Never publish probe frames."""
    welcome = read(short.PAIRS[0] + "_confirmed")
    box = view.surface(welcome, tg.welcome_button(welcome))
    cursor = read("move_to_settings_cursor")
    for action, key, before in zip(ACTIONS, EARLY, (welcome, cursor), strict=True):
        if not changed(action, before, read(key), box):
            raise ValueError("unverified visual response")
        if (sample[timing.KEY]["events"][key]["previous_end_ns"] is not None
                and changed(action, before, read(key + "_prior"), box)):
            raise ValueError("previous capture already met the area test")


def aggregate(rows):
    guest, host = zip(*(check(row) for row in rows))
    result = {}
    for action in ACTIONS:
        samples = []
        for record in guest:
            data = record[action]
            read, commit, accepted = [data[k] for k in FIELDS[4:7]]
            samples.append(dict(release_read_ns=read, release_commit_ns=commit,
                                release_accepted_ns=accepted, read_commit_ns=commit-read,
                                commit_accepted_ns=accepted-commit))
        result[action] = short.spread(samples)
    return dict(guest=result, possible_animation=1, host_observed_ns=short.spread(host))
