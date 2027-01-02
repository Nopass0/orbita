"""Rotate the virtual handset by changing the accelerometer, never the screenshot.

A raw frame is always captured first. The optional logical view is an exact
transpose of that scanout for inspecting the guest in reading order.
"""
from PIL import Image


_PANEL = (480, 1040)
_POSE = {0: "portrait", 90: "right", 270: "left"}


def size(angle):
    if angle not in _POSE:
        raise ValueError("unsupported accelerometer pose")
    return _PANEL if angle == 0 else _PANEL[::-1]


def physical(angle, x, y):
    """Convert a point in the app's logical screen to a tablet position."""
    width, height = size(angle)
    if not (0 <= x < width and 0 <= y < height):
        raise ValueError("tap outside logical screen")
    if angle == 90:
        return height - 1 - y, x
    if angle == 270:
        return y, width - 1 - x
    return x, y


def logical(frame, angle):
    """Logical display in reading order, without sampling or interpolation."""
    size(angle)
    if len(frame) != 3 * _PANEL[0] * _PANEL[1]:
        raise ValueError("wrong physical panel")
    image = Image.frombytes("RGB", _PANEL, frame)
    if angle == 0:
        return image
    turn = Image.Transpose.ROTATE_90 if angle == 90 else Image.Transpose.ROTATE_270
    return image.transpose(turn)


def presented(serial, angle):
    width, height = size(angle)
    marker = f" rot={angle} "
    index = serial.find(marker)
    return (index >= 0 and
            f"phone scanout={width}x{height} presented" in serial[index + len(marker):])


def turn(phone, hub, name, angle, ready=lambda image: True, timeout=70):
    """Wait for a new hardware report, modeset, present and caller's predicate."""
    size(angle)
    offset = phone.log.stat().st_size
    if not hub.update("pose " + _POSE[angle]):
        raise RuntimeError("accelerometer update rejected")

    def check(frame):
        with phone.log.open("rb") as stream:
            stream.seek(offset)
            if not presented(stream.read().decode(errors="replace"), angle):
                return False
        return ready(logical(frame, angle))

    raw = phone.frame(name, check, timeout=timeout)
    image = logical(raw, angle)
    if angle:
        image.save(phone.out / (name + "-logical.ppm"))
    return image
