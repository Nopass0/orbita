"""Observe the public 4:3 WPT white clip in the guest's P6 framebuffer.

A moving scrubber is a UI check, distinct from decoder presentation
counters. No clock text, OCR, inferred frame rate, or host video player.
"""
from itertools import groupby


def transport(frame):
    """Find the video rectangle and the native 38px glass control bar."""
    width, height, rgb = frame
    # Stay above the pointer left by navigation on desktop.
    x, y = width // 2, height * 9 // 20

    def white(x, y):
        i = (y * width + x) * 3
        return rgb[i:i+3] == b"\xff\xff\xff"

    if not white(x, y):
        return None
    left, right = x, x + 1
    while left and white(left - 1, y):
        left -= 1
    while right < width and white(right, y):
        right += 1
    if right - left < 256:
        return None
    top = y
    while top and white(left + 2, top - 1):
        top -= 1
    bottom = top + round((right - left) * .75)
    if (not top or not top < y < bottom <= height or not white(left + 2, bottom - 3)
            or (bottom + 3 < height and white(left + 2, bottom + 3))):
        return None

    # The video element fills the viewport on desktop. Its control
    # bar spans both black pillars even when the image itself is narrower.
    def black(x):
        i = (y * width + x) * 3
        return max(rgb[i:i+3]) < 6

    while left and black(left - 1):
        left -= 1
    while right < width and black(right):
        right += 1
    bar = bottom - 6 - 19
    return left, right, bar


def thumb(frame, controls):
    """Return the centre of the white handle, excluding button and time."""
    width, _, rgb = frame
    left, right, y = controls

    def handle_pixel(x):
        # Filled tracks can be bright too. The knob extends on both sides.
        return all(min(rgb[i:i+3]) >= 213 for i in (
            ((y - 4) * width + x) * 3, ((y + 4) * width + x) * 3))

    for lit, run in groupby(range(left + 40, right - 64), handle_pixel):
        if lit:
            pixels = list(run)
            if 10 <= len(pixels) <= 33:
                return (pixels[0] + pixels[-1]) // 2
    return None
