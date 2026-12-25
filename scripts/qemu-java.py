#!/usr/bin/env python3
"""Exercise the native Java interpreter from a real Orbita guest terminal.

All three programs are built locally from this repository's Java test sources.
All changes go to a fresh temporary OrbitaFS disk. No network is attached.
"""
from pathlib import Path
import runpy

from gui_fixture import actions, arguments, changed, gui, run, touch


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def exercise(qmp, out, root, verifier, *, portrait=False, replay=False):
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
    command("java -jar order.jar 7")
    after_link = capture("order")
    require(difference(after_jar, after_link, area) > 0.001, "no new multi-class output")
    command("java sum.class total > sum")
    require(persisted("sum") == b"total = 31\n", "unexpected class result")
    command("java -jar orbit.jar 12 > fib")
    require(persisted("fib") == b"F(12) = 144\n", "unexpected JAR result")
    command("java -jar order.jar > cart")
    require(persisted("cart") == b"Items 3 = 447\n", "unexpected multi-class output")
    print("JAVA_MULTICLASS_PASS", flush=True)
    command("cat sum fib cart")
    redirected = capture("redirect")
    command("compat open order.jar")
    review = capture("review")
    require("java review offloaded to AP worker" in log.read_text(errors="replace"),
            "JAR review ran outside the worker")
    card = (23, 137, 443, 354) if portrait else (655, 392, 1201, 721)
    require(difference(redirected, review, card) > 0.07, "JAR review missing")
    if portrait:
        phone.tap(334, 944)
    else:
        touch(qmp, 1024, 755)
    result = capture("result")
    require(difference(review, result, card) > 0.02, "no JAR result after approval")
    print("JAVA_REVIEW_PASS", flush=True)
    if replay:
        # Editing is always a distinct operation from approval. The original
        # checked bytes remain the same even when the invocation changes.
        if portrait:
            phone.tap(84, 944)
        else:
            touch(qmp, 720, 755)
        edit = capture("edit")
        require(difference(edit, result, card) > 0.02, "edit did not return to the review")
        if portrait:
            phone.tap(230, 829)
            keyboard = capture("keyboard")
            require(difference(keyboard, edit, (21, 786, 460, 940)) > 0.17,
                    "phone keyboard did not appear")
            phone.tap(35, 952)  # 123
            phone.settle()
            phone.tap(310, 776)  # 7
            phone.settle()
            phone.tap(444, 952)  # Enter closes the keyboard, without executing the JAR.
            field = (34, 791, 453, 851)
            digits = (75, 261, 169, 293)
        else:
            touch(qmp, 920, 640)
            gui["wait_for_gui_cycles"](log, 1)
            key("7")
            key("ret")
            field = (645, 605, 1210, 658)
            digits = (688, 518, 776, 546)
        typed = capture("arguments")
        require(difference(edit, typed, field) > 0.003, "argument was not accepted")
        require(difference(edit, typed, card if portrait else (680, 405, 1170, 555)) < 0.018,
                "enter executed the program or dismissed the review")
        if portrait:
            phone.tap(334, 944)
        else:
            touch(qmp, 1024, 755)
        replayed = capture("replayed")
        require(difference(typed, replayed, card) > 0.02, "run did not show a transcript")
        require(difference(result, replayed, digits) > 0.014, "unchanged result after setting 7")
        print("JAVA_ARGUMENTS_REPLAY_PASS", flush=True)
    markers = log.read_text(errors="replace")
    require(markers.count("UEFI entry reached") == 1, "unexpected second boot")
    require("PANIC:" not in markers and "Exception Type" not in markers, "guest error")
    print("JAVA_CLASS_AND_JAR_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--phone", action="store_true", help="use 480x1040 and enable Developer by touch")
    parser.add_argument("--arguments", action="store_true", help="edit and rerun through the review")
    args = parser.parse_args()
    run(args, lambda *data: exercise(*data, portrait=args.phone, replay=args.arguments),
        cpus=2, portrait=args.phone, seed="seed-java")
