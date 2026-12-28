"""Check an Orbita Paint project against its original, frozen QMP desktop."""


def check_capture(background, pasted, frame, size):
    """Check every interior sample and the complete transparent margins."""
    width, height, source = frame
    if (width, height) != (1920, 1080) or len(source) != width * height * 3:
        raise ValueError("a 1920x1080 RGB24 desktop is required")
    w, h = size
    if abs(w - 960) > 5 or abs(h - 540) > 5:
        raise ValueError(f"unexpected screenshot size {w}x{h}")
    if len(background) != 640 * 416 * 4 or any(background) or len(pasted) != len(background):
        raise ValueError("the original layer must remain transparent")
    rows = h * 640 // w
    first = (416 - rows) // 2
    alpha = pasted[3::4]
    start = first * 640
    end = start + rows * 640
    if any(pasted[:4 * start]) or any(pasted[4 * end:]) or alpha[start:end] != b"\xff" * (end - start):
        raise ValueError("bad opacity, fit or centering of the pasted layer")

    # The pointer uses normalized coordinates and can land a few pixels
    # away. Exclude the crosshair at (0,0) of the frozen selection.
    xs = [(2 * x + 1) * w // 1280 for x in range(640)]
    ys = [(2 * y + 1) * h // (2 * rows) for y in range(rows)]

    def equal(x, y, left, top):
        before = ((top + ys[y]) * width + left + xs[x]) * 3
        after = ((first + y) * 640 + x) * 4
        return source[before:before+3] == pasted[after:after+3]

    probes = [(x, y) for y in range(12, rows-12, 37) for x in range(12, 628, 57)]
    for left in range(450, 461):
        for top in range(363, 374):
            if all(equal(x, y, left, top) for x, y in probes) and all(
                equal(x, y, left, top) for y in range(12, rows-12) for x in range(12, 628)
            ):
                return dict(origin=[left, top], layer=[640, rows],
                            matched_pixels=616 * (rows - 24))
    raise ValueError("saved foreground differs from the selected desktop pixels")
