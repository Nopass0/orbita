"""Retrospective observations of a fading Weston surface at the stock 1080p scale.

Keep a short history of already captured frames. Analyse it only after
the ordinary first-frame, moving-surface and return-to-Files checks.
No additional QMP traffic, timers or calls into the guest.
"""
from collections import deque

import frame_timing


def disc(frame, center):
    """Recognize the light rim and colour variation on four radii during opacity changes."""
    width, height, rgb = frame
    if (width, height) != (1920, 1080) or len(rgb) != width * height * 3:
        raise ValueError("expected a full desktop")
    x, y = center
    if not 480 <= x <= width-480 or not 300 <= y <= height-300:
        raise ValueError("unexpected client location")

    def pixel(cx, cy):
        pos = 3*(cy*width+cx)
        return rgb[pos:pos+3]

    def distance(a, b):
        return sum(abs(u-v) for u, v in zip(a, b))

    # The configured 84% opacity may produce a grey rim. Sample all
    # four sides, away from the header, pointer, corners and black body.
    edges = [(dx, dy) for dx in (-468, 468) for dy in range(-120, 121, 40)]
    edges += [(dx, dy) for dy in (-288, 288) for dx in range(-240, 241, 80)]
    if sum(min(pixel(x+dx, y+dy)) >= 188 for dx, dy in edges) < 25:
        return None
    best = None
    for cx in range(x-2, x+3):
        for cy in range(y-3, y+7):
            rings = []
            agreement = 0
            for radius in range(8, 200, 4):
                colour = pixel(cx+radius, cy)
                rings.append(colour)
                agreement += max(distance(colour, pixel(cx+i, cy+j))
                                 for i, j in ((-radius, 0), (0, radius), (0, -radius))) <= 112
            varied = sum(distance(a, b) > 60 for a, b in zip(rings, rings[1:]))
            if agreement >= 32 and varied >= 17:
                best = max(best or (0, 0, cx, cy), (agreement, varied, cx, cy))
    return best[2:] if best else None


class Opening:
    """At most 48 MiB of existing screenshots. Do not move the original timestamps."""

    def __init__(self):
        self.saved = deque(maxlen=8)
        self.total = 0

    def add(self, frame, when):
        self.saved.append((frame, when))
        self.total += 1

    def report(self, folder, pressed, released, strict, center):
        previous = None
        for frame, when in self.saved:
            if not pressed < released <= when.start < when.finish <= strict:
                raise ValueError("opening samples out of order")
            if previous is not None and previous.finish > when.start:
                raise ValueError("overlapping opening probes")
            position = disc(frame, center)
            if position is not None:
                with (folder / "small-opening.ppm").open("xb") as stream:
                    stream.write(b"P6\n1920 1080\n255\n")
                    stream.write(frame[2])
                return dict(center=position, samples=self.total, discarded=self.total-len(self.saved),
                            press=frame_timing.bounds(pressed, previous, when),
                            release=frame_timing.bounds(released, previous, when),
                            strict_lag_ns=strict-when.finish)
            previous = when
        raise ValueError("no corroborated Weston surface in the opening samples")
