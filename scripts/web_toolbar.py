"""Verify that phone chrome wins hit testing without hiding the end of a site."""


def sources(folder):
    return {
        "/coast": ("text/html", (folder / "toolbar.html").read_bytes()),
        "/pier": ("text/html", b"<title>Pier</title><h1>Lighthouse pier</h1>"),
        "/return": ("text/html", b"""<title>Harbour</title>
            <style>body{background:#205756;color:white;padding:40px 22px}</style>
            <h1>North harbour</h1><p>The walk is complete.</p>"""),
        "/arrival": ("text/html", b"""<title>Breakwater light</title>
            <style>body{background:#144960;color:white;padding:40px 22px}</style>
            <small>COASTAL ATLAS &nbsp; / &nbsp; 04</small>
            <h1>Breakwater light</h1><p>You reached the final stop.</p>"""),
    }


def underlay(screen):
    """Check the page at both outside edges, and the material over its centre."""
    width, height, pixels = screen
    if (width, height) != (480, 1040):
        raise RuntimeError("toolbar probe needs 480x1040 phone scanout")

    def visible(xs, ys=range(944, 958), ink=(49, 225, 192)):
        hits = 0
        for y in ys:
            for x in xs:
                i = 3 * (y * width + x)
                red, green, blue = pixels[i:i + 3]
                if abs(red - ink[0]) < 12 and abs(green - ink[1]) < 12 and abs(blue - ink[2]) < 12:
                    hits += 1
        return hits

    if min(visible(range(1, 10)), visible(range(470, 479))) < 64:
        raise RuntimeError("page stripe does not reach both sides of the toolbar")
    # A flat strip sampled at the bottom of the old viewport must fail,
    # even if the sampled color happens to match the target link.
    if visible(range(1, 10), range(916, 924), (20, 73, 96)) < 38:
        raise RuntimeError("toolbar flattened adjacent parts of the page")
    if visible(range(200, 280)) >= 700:
        raise RuntimeError("missing trusted address field over the link")


def covered_link(server):
    if server.seen != ["/coast"]:
        raise RuntimeError("bottom controls activated an underlying link")


def check(handset, key, server, command, capture, serial, base, wait_for, button_center, require_area):
    command(base + "/coast")
    wait_for(server, "/coast", serial)
    first = capture("toolbar-overlay")
    underlay(first)
    handset.tap(241, 950)
    edit = capture("toolbar-edit")
    covered_link(server)
    # A blocked touch alone is insufficient. The address editor must open.
    begin, end = 3 * 480 * 916, 3 * 480 * 990
    if sum(abs(a - b) > 18 for a, b in zip(first[2][begin:end], edit[2][begin:end])) < 4500:
        raise RuntimeError("address field did not respond")
    key("esc")
    handset.settle(2)
    covered_link(server)
    handset.swipe(240, 768, 240, 180)
    handset.settle(2)
    bottom = capture("toolbar-end")
    covered_link(server)
    link = (179, 69, 40)
    # Locate the actual link above the navigation material, excluding
    # any matching tint or gesture-band color at the bottom of the screen.
    reachable = 480, 918, bottom[2][:3 * 480 * 918]
    require_area(reachable, link, 26000)
    x, y = button_center(reachable, link, covered=True)
    if not 450 <= y < 918:
        raise RuntimeError("last link is still hidden behind the address bar")
    handset.tap(x, y)
    wait_for(server, "/arrival", serial)
    require_area(capture("toolbar-arrival"), (20, 73, 96), 80000)
    if server.seen != ["/coast", "/arrival"]:
        raise RuntimeError("unexpected navigation from the covered link")
    # Keep the finger down across repaints while the keyboard moves the
    # address field. Typing must replace all of /arrival, even its suffix.
    handset.move(146, 950)
    handset.button(True)
    handset.settle(2)
    handset.button(False)
    capture("toolbar-selected")
    command(base + "/return")
    handset.settle(2)
    if server.seen != ["/coast", "/arrival", "/return"]:
        raise RuntimeError("first contact did not select the whole URL for replacement")
    require_area(capture("toolbar-replaced"), (32, 87, 86), 80000)
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print(f"BROWSER_TOOLBAR_PASS covered at 241,950, last link tapped at {x},{y}, full URL replaced",
          flush=True)
