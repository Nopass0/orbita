"""Require a visible JavaScript response in the original offline browser."""
import desktop_browser_page as page
import frame_timing


# Same stroke count as the inert document. The inline handler resolves
# bgColor on the document and id on the button. It contacts no origin.
URL = ("data:text/html,%3cbody%20bgcolor=teal%3e%3cbutton%20id=red%20style="
       "font-size:56px;background:gold%20onclick=bgColor=id%3eRUN")
RED = bytes((255, 0, 0))


def _letters(points, width, height):
    # Distinguish the RUN label from a coloured block, an icon or a
    # horizontal rule. Accept proportional and fixed-width browser fonts.
    glyphs = page._glyphs(points)
    if len(glyphs) != 3:
        return False
    for glyph, holes in zip(glyphs, (1, 0, 0), strict=True):
        xs, ys = zip(*glyph)
        x, y = min(xs), min(ys)
        w, h = max(xs) - x + 1, max(ys) - y + 1
        if not (.10*width <= w <= .35*width and .35*height <= h <= .88*height):
            return False
        if page._holes({(i-x, j-y) for i, j in glyph}, w, h) != holes:
            return False
    return True


def button(frame, background):
    """Find the gold button only in a complete, unobstructed Yandex page."""
    rgb = page._rgb(frame)
    if not page._chrome(rgb):
        return None

    def pixel(x, y):
        p = 3*(page.W*y+x)
        return rgb[p:p+3]

    if pixel(1032, 609) != background:
        return None
    gold = [(x, y) for y in range(335, 481) for x in range(482, 762) if pixel(x, y) == page.GOLD]
    if not gold:
        return None
    xs, ys = zip(*gold)
    x, y = min(xs), min(ys)
    w, h = max(xs) - x + 1, max(ys) - y + 1
    if not (486 <= x <= 506 and 337 <= y <= 358 and 65 <= w <= 250 and 34 <= h <= 118
            and 1.35*h <= w <= 3.1*h and len(gold) >= .45*w*h):
        return None
    # Keep the rest of the viewport unchanged. The focus ring can extend
    # a few pixels past the painted interior when the pointer leaves.
    for j in range(338, 816, 7):
        for i in range(485, 1376, 7):
            if not (x-6 <= i < x+w+6 and y-6 <= j < y+h+6) and pixel(i, j) != background:
                return None
    ink = set()
    for j in range(y+3, y+h-3):
        for i in range(x+3, x+w-3):
            r, g, b = pixel(i, j)
            if b > 80 or abs(215*r-255*g) > 11500:
                return None
            if r < 158 and g < 145:
                ink.add((i-x, j-y))
    if not .035*w*h <= len(ink) <= .49*w*h or not _letters(ink, w, h):
        return None
    return x, y, w, h


class ButtonPage(page.Page):
    """Send exactly one click after independent pre-click confirmations."""

    actions = page.ACTIONS + ("activate",)
    url = URL

    def detect(self, step, frame):
        if step < len(page.ACTIONS):
            return super().detect(step, frame)
        if step == len(page.ACTIONS):
            return button(frame, page.TEAL)
        if button(frame, RED) == self.panel:
            return self.panel
        return None

    def confirm(self, step, actual, first, sample):
        if step < len(page.ACTIONS):
            return False
        if step == len(page.ACTIONS):
            self.panel = actual
            x, y, w, h = self.panel
            self.target = (x+w//2, y+h//2)
            self.report.update(panel=list(actual), text="RUN", button_target=list(self.target),
                               page=frame_timing.bounds(self.start, self.missing, first),
                               button_confirmed_ns=sample.finish-self.start)
            return False
        click = self.report["presses"][-1]["start_ns"]
        self.report.update(rendered=True, confirmed_ns=sample.finish-self.start,
                           click_ns=click, response_upper_ns=first.finish-self.start-click,
                           release_upper_ns=first.finish-self.start-self.report["release_ns"],
                           response=frame_timing.bounds(self.start, self.missing, first))
        return True
