#!/usr/bin/env python3
"""Exercise the native Java interpreter from a real Orbita guest terminal.

Both programs are built locally from this repository's Java test sources.
All changes go to a fresh temporary OrbitaFS disk. No network is attached.
"""
from pathlib import Path
import runpy

from gui_fixture import actions, arguments, changed, gui, run


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def exercise(qmp, out, root, verifier, *, portrait=False):
    log = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "java")

    def command(text):
        def send(*codes, hold):
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](text, send)
        key("ret")
        gui["wait_for_gui_cycles"](log, 1)

    if portrait:
        mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
        phone = mobile["Phone"](qmp, out, root)
        mobile["developer_page"](phone, enable=True, prefix="java-")
        phone.tap(175, 298)

        def phone_frame(name):
            phone.settle(2)
            return phone.frame("java-" + name)

        capture = phone_frame
        difference = mobile["fraction"]
        area = (9, 109, 470, 848)
    else:
        gui["wait_ready"](log, "software", 120)
        key("ctrl", "alt", "t")
        difference = changed
        area = (465, 190, 1290, 812)
    before = capture("terminal")
    command("java sum.class")
    after_class = capture("class")
    require(difference(before, after_class, area) > 0.001, "no new class output")
    require("java offloaded to AP worker" in log.read_text(errors="replace"),
            "Java did not reach an AP worker")
    command("java -jar orbit.jar 20")
    after_jar = capture("jar")
    require(difference(after_class, after_jar, area) > 0.001, "no new JAR output")
    command("java sum.class total > sum")
    require(persisted("sum") == b"total = 31\n", "unexpected class result")
    command("java -jar orbit.jar 12 > fib")
    require(persisted("fib") == b"F(12) = 144\n", "unexpected JAR result")
    command("cat sum fib")
    capture("redirect")
    markers = log.read_text(errors="replace")
    require(markers.count("UEFI entry reached") == 1, "unexpected second boot")
    require("PANIC:" not in markers and "Exception Type" not in markers, "guest error")
    print("JAVA_CLASS_AND_JAR_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--phone", action="store_true", help="use 480x1040 and enable Developer by touch")
    args = parser.parse_args()
    run(args, lambda *data: exercise(*data, portrait=args.phone),
        cpus=2, portrait=args.phone, seed="seed-java")
