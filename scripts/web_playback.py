"""Observe the WPT white clip and the Orbita HLS test chart in the guest's P6 framebuffer.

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


def chart_transport(frame, *, picture=False):
    """Locate the testsrc2 colour bars and the full native HLS controls."""
    width, height, rgb = frame
    x = width // 2

    def pixel(x, y):
        i = (y * width + x) * 3
        return rgb[i:i+3]

    def bright(x, y):
        return max(pixel(x, y)) >= 96

    # The final chart row is unobscured. Check its six colours before
    # trusting the control coordinates, including under letterboxing.
    colours = ((1, 0, 0), (0, 1, 0), (1, 1, 0), (0, 0, 1), (1, 0, 1), (0, 1, 1))
    for y in range(height - 1, 170, -1):
        if not bright(x, y):
            continue
        if y + 1 < height and sum(abs(a-b) for a, b in
                                  zip(pixel(x, y), pixel(x, y+1))) < 80:
            continue
        left, right = x, x + 1
        while left and bright(left - 1, y):
            left -= 1
        while right < width and bright(right, y):
            right += 1
        span = right - left
        top = y + 1 - round(2 * span / 3)
        if span < 256 or top < 0:
            continue
        if any(abs(value - expected * 255) > 55
               for k, colour in enumerate(colours)
               for value, expected in zip(pixel(left + (2*k+1)*span // 12, y), colour)):
            continue
        if picture:
            return left, top, right, y + 1
        mid = (top + y) // 2
        while left and max(pixel(left - 1, mid)) < 6:
            left -= 1
        while right < width and max(pixel(right, mid)) < 6:
            right += 1
        return left, right, y + 1 - 6 - 19
    return None


def chart_frames(folder):
    """Compare the two public HLS endpoint pictures against the offline FFmpeg references."""
    from pathlib import Path
    import runpy
    from PIL import Image

    refs = runpy.run_path(str(Path(__file__).with_name("qemu-hls.py")))["FRAMES"]
    result = []
    for stage, expected in (("first", 0), ("page", 11)):
        with Image.open(folder / f"online-{stage}.ppm") as frame:
            if not result:
                rect = chart_transport((*frame.size, frame.tobytes()), picture=True)
                if not rect:
                    raise RuntimeError("no HLS test bars in the first capture")
                left, top, right, bottom = rect
                crop = left, top, right, top + round((bottom - top) * 44 / 64)
                size = frame.size
            if frame.size != size:
                raise RuntimeError("HLS viewport changed during playback")
            image = frame.crop(crop).resize((8, 4), Image.Resampling.BOX).tobytes()
            distances = {n: round(sum(abs(a-b) for a, b in zip(image, ref)) / len(ref), 2)
                         for n, ref in refs.items()}
            if min(distances, key=distances.get) != expected or distances[expected] > 8:
                raise RuntimeError(f"HLS picture {expected} differs from FFmpeg {distances}")
            result.append(dict(frame=expected, rgb_mae=distances[expected]))
    return result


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
