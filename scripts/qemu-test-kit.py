#!/usr/bin/env python3
"""Exercise the guide, shell, ORBIMG, PE and APK in an offline UEFI test image.

The host only sends input, samples screenshots and reads a disposable disk.
No example runs directly on the host. No initial programs are installed.
"""
from pathlib import Path

from gui_fixture import actions, arguments, gui, run
from test_kit_fixture import Kit, MODE

ROOT = Path(__file__).resolve().parents[1]
COUNTER = ROOT / "crates/orbita-apk/tests/counter/Counter.apk"


def difference(a, b, rect, threshold=32):
    """Count changed pixels inside a bounded area, excluding the cursor."""
    if a[:2] != MODE[:2] or b[:2] != MODE[:2]:
        raise AssertionError("unexpected frame size")
    x0, y0, x1, y1 = rect
    if not (0 <= x0 < x1 <= MODE[0] and 0 <= y0 < y1 <= MODE[1]):
        raise ValueError("invalid sample region")
    old, new = a[2], b[2]
    changed = 0
    for y in range(y0, y1):
        for x in range(x0, x1):
            i = (y * MODE[0] + x) * 3
            delta = abs(old[i] - new[i]) + abs(old[i+1] - new[i+1]) + abs(old[i+2] - new[i+2])
            changed += delta >= threshold
    return changed


def exercise(qmp, out, root, verifier):
    kit = Kit(qmp, out, root)
    persist = actions(qmp, out, root, verifier, "kit")[-1]
    kit.wait("test-kit ready, new files=19")
    kit.wait("gui first frame")
    home = gui["desktop_baseline"](kit.capture, "home", timeout=70)
    kit.click(60, 570, twice=True)
    guide = kit.capture("guide")
    if gui["sample_diff"](home, guide) < .4:
        raise AssertionError("desktop guide did not open")
    kit.key("ctrl", "m")
    source = kit.capture("source")
    kit.key("ctrl", "m")
    reader = kit.capture("reader")
    body = (235, 175, 903, 548)
    if (difference(guide, source, body) < 5000 or
            difference(reader, source, body) < 5000 or difference(guide, reader, body) > 1000):
        raise AssertionError("Ctrl+M did not restore the Markdown reader")
    kit.key("spc")
    commands = kit.capture("commands")
    if difference(reader, commands, body) < 5000:
        raise AssertionError("Markdown page did not advance")

    # The terminal inherits the guide's folder. Use the paths exactly as
    # documented, then verify stdout including the line endings for each program.
    kit.key("ctrl", "alt", "t")
    kit.wait("desktop: builtin terminal opened")
    kit.cycles()

    def enter(command, *, compound=False):
        kit.text(command)
        if compound:
            kit.key("semicolon")
            kit.text(" pwd")
        kit.key("ret")
        kit.cycles(1)

    for command, output, data in (
        ("sh /home/user/Lab/Scripts/hello.sh", "script", b"Hello Linux\nHello Windows\nHello Android\nReady\n"),
        ("compat run /home/user/Lab/Apps/hello.orbimg", "linux", b"Hello from Linux\n"),
        ("compat run /home/user/Lab/Apps/hello.exe", "windows", b"Hello from Windows\r\n"),
    ):
        enter(f"{command} > /home/user/{output}", compound=True)
        persist(output, data)
    persist("Lab/Apps/hello.orbimg", (ROOT / "assets/test-kit/hello.orbimg").read_bytes())
    serial = (root / "serial.log").read_text(errors="replace")
    if (serial.count("native: Linux ring3") != 1 or serial.count("native: Windows ring3") != 1
            or "compat offloaded to AP worker" in serial):
        raise AssertionError("both reviewed x64 examples must execute directly in user mode")
    kit.key("ctrl", "l")
    enter("cat /home/user/script /home/user/linux /home/user/windows")
    kit.capture("programs")

    # Both word sizes must see the same explicitly selected document,
    # including UTF-8 bytes and the Windows line ending. Neither process
    # acquires the ability to enumerate or modify the rest of the folder.
    offset = len(serial)
    folder = "/home/user/Lab/Apps"
    note = "Добро пожаловать в Orbita OS!\r\n".encode()
    for reader, output in (("reader32.exe", "read32"), ("reader.exe", "read64")):
        enter(f"compat run --input {folder}/note.txt {folder}/{reader} > /home/user/{output}",
              compound=True)
        persist(output, note)
    persist("Lab/Apps/note.txt", note)
    log = kit.serial.read_text(errors="replace")[offset:]
    if (log.count("native: Windows ring3") != 2 or log.count("native: PE32 ring3") != 1
            or "compat offloaded" in log):
        raise AssertionError("document readers did not run directly")
    enter("cat /home/user/read32 /home/user/read64")
    kit.capture("documents")

    enter("compat open /home/user/Lab/Apps/window.exe")
    review = kit.capture("review")
    marker = "native: Windows dialog parked pid="
    offset = len(kit.serial.read_text(errors="replace"))
    kit.click(720, 642)
    kit.wait(marker, offset)
    prompt = kit.capture("prompt")
    kit.click(748, 538)
    result = kit.capture("result")
    log = kit.serial.read_text(errors="replace")[offset:]
    if (log.count(marker) != 1 or log.count("native: Windows dialog resumed pid=") != 1
            or log.count("native: Windows ring3") != 1 or "compat offloaded" in log):
        raise AssertionError("Windows program did not resume natively")
    if difference(review, prompt, body) < 5000 or difference(prompt, result, body) < 5000:
        raise AssertionError("the Windows dialog did not produce a result")
    kit.key("alt", "f4")
    kit.cycles()
    enter("android install /home/user/Lab/Apps/Counter.apk")
    install = kit.capture("install")
    kit.click(710, 640)
    persist("Android/dev.orbita.counter.apk", COUNTER.read_bytes())
    installed = kit.capture("installed")
    if difference(install, installed, (376, 615, 940, 664)) < 500:
        raise AssertionError("the installation controls did not change")
    kit.click(720, 642)
    initial = kit.capture("counter")
    kit.click(641, 476)
    plus = kit.capture("plus")
    kit.click(641, 539)
    minus = kit.capture("minus")
    digits = (594, 379, 690, 435)
    if min(difference(a, b, digits) for a, b in
           [(initial, plus), (plus, minus), (initial, minus)]) < 60:
        raise AssertionError("the Android counter did not respond to both buttons")
    print("X86_64_OFFLINE_TEST_KIT_PASS", flush=True)


if __name__ == "__main__":
    args = arguments(__doc__).parse_args()
    if not args.verifier.is_file():
        raise FileNotFoundError("build gui_workflow_disk")
    run(args, exercise, desktop_mode=MODE)
