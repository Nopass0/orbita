#!/usr/bin/env python3
"""Exercise a real PE32+ USER32 prompt and both return paths inside Orbita.

Only the local Rust-built sample from tests/examples/window.rs is seeded.
The host never opens, installs or runs an external Windows application.
"""
from gui_fixture import actions, arguments, changed, gui, run, touch


def require(value, detail):
    if not value:
        raise RuntimeError(detail)


def button_row(frame, bounds):
    """Find the blue primary button in a bounded default-theme card."""
    width, _, rgb = frame
    x0, y0, x1, y1 = bounds
    rows = []
    for y in range(y0, y1):
        count = 0
        for x in range(x0, x1, 3):
            index = (y * width + x) * 3
            red, green, blue = rgb[index:index + 3]
            count += blue - red >= 70 and blue - green >= 22
        if count >= (x1 - x0) / 5:
            rows.append(y)
    require(30 <= len(rows) <= 65 and rows[-1] - rows[0] <= 65,
            f"expected a single active button in {bounds}, saw {len(rows)} rows")
    return rows[len(rows) // 2]


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "window")
    gui["wait_ready"](serial, "software", 120)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)

    def type_text(text):
        def send(*codes, hold):
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](text, send)

    def command(text):
        type_text(text)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 2)

    def copied_answer(label, expected):
        # The input consists only of our fixed arithmetic/cancel strings.
        # The Orbita single-line field strips line endings on paste.
        touch(qmp, 960, 755)
        gui["wait_for_gui_cycles"](serial, 1)
        key("ctrl", "w")
        gui["wait_for_gui_cycles"](serial, 2)
        type_text("echo ")
        key("ctrl", "v")
        command(" > " + label)
        require(persisted(label) == expected, "unexpected application reply")
        print(label, expected, flush=True)

    marker = "compat offloaded to AP worker"
    area = (675, 379, 1215, 724)
    for label, accept, expected in (("accepted", True, b"6 x 7 = 42"), ("cancelled", False, b"Cancelled")):
        command("compat open window.exe")
        review = capture(label + "-review")
        if accept:
            require(marker not in serial.read_text(errors="replace"),
                    "review started the worker without approval")
        touch(qmp, 1024, 755)
        prompt = capture(label + "-dialog")
        require(changed(review, prompt, area) > 0.02, "no native question")
        require(marker in serial.read_text(errors="replace"), "no interpreter worker")
        y = button_row(prompt, (997, 532, 1101, 717))
        touch(qmp, 1040 if accept else 827, y)
        result = capture(label + "-result")
        require(changed(prompt, result, area) > 0.02, "no continuation result")
        copied_answer(label, expected)
    capture("verified")
    log = serial.read_text(errors="replace")
    require(log.count("UEFI entry reached") == 1, "unexpected reboot")
    require("PANIC:" not in log and "Exception Type" not in log, "guest fault")
    print("COMPAT_USER32_MESSAGEBOX_PASS", flush=True)


if __name__ == "__main__":
    run(arguments(__doc__).parse_args(), exercise, cpus=2, seed="seed-window")
