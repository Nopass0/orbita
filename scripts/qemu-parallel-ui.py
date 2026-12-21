#!/usr/bin/env python3
"""Exercise concurrent user execution, six SDK windows, or a persistent override."""
import argparse
from pathlib import Path
import re
import runpy
import subprocess
import time

helpers = runpy.run_path(str(Path(__file__).with_name("qemu-native-app.py")))
Qmp, wait_for = helpers["Qmp"], helpers["wait_for"]
read_serial, read_ppm = helpers["read_serial"], helpers["read_ppm"]
APPS = {"calculator", "monitor", "about", "files", "images", "settings"}


def intervals(log):
    """Ignore a line that is still being written by the guest."""
    return re.findall(r"gui timings backend=gop frame_samples=\d+ frame_p95_ms=[\d.]+ "
                      r"input_samples=\d+ input_p95_ms=\d+\.\d+\r?(?=\n)", log)


def check_overlap(log):
    """Require intersecting user intervals and real timer stops on both workers."""
    match = re.search(
        r"desktop: ring3 overlap pid=(\d+) apic=(\d+) pid=(\d+) apic=(\d+) tsc=(\d+)", log)
    assert match, "no concurrent user intervals observed"
    a, cpu_a, b, cpu_b, ticks = map(int, match.groups())
    assert a != b and cpu_a != cpu_b and ticks >= 10000, match.group()
    tasks = {int(pid): int(count) for pid, count in re.findall(
        r"desktop job cpu-probe exit=0 slices=\d+ pid=(\d+) ap_ticks=(\d+)", log)}
    assert tasks.get(a, 0) and tasks.get(b, 0), tasks
    return match.group()


def exercise(qmp, serial, out, boot=None, smp=False, measure=False, load=False):
    def wait(marker, offset=0):
        return wait_for(serial, 45, lambda log: marker in log[offset:], marker)

    def move(x, y, delay=.22):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(v * 32767 / size)}}
            for axis, v, size in [("x", x, 1920), ("y", y, 1080)]])
        time.sleep(delay)

    def button(down):
        qmp.call("input-send-event", events=[
            {"type": "btn", "data": {"button": "left", "down": down}}])
        time.sleep(.22)

    def click(x, y):
        move(x, y)
        button(True)
        button(False)

    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.11)

    def command(text):
        for c in text:
            keys({" ": "spc", "/": "slash", ".": "dot", "-": "minus",
                  ";": "semicolon"}.get(c, c))
        keys("ret")
        time.sleep(.3)

    def capture(name):
        time.sleep(.45)
        path = (out / (name + ".ppm")).resolve()
        qmp.call("screendump", filename=str(path))
        width, height, rgb = read_ppm(path)
        assert (width, height) == (1920, 1080)
        return rgb

    def patch(rgb, where):
        x, y = map(int, where)
        return b"".join(rgb[(i * 1920 + x + 35) * 3:(i * 1920 + x + 325) * 3]
                        for i in range(y + 60, y + 390))

    log = wait("gui timings backend=gop")
    if smp:
        keys("ctrl", "alt", "t")
        time.sleep(.8)
        command("bg cpu-probe 1; bg cpu-probe 2")
        log = wait_for(serial, 45, lambda s: s.count("desktop job cpu-probe exit=") >= 2,
                       "completion of both CPU workloads")
        print(check_overlap(log))
        command("bg cpu-probe fault")
        log = wait("desktop job cpu-probe exit=139")
        command("bg cpu-probe 1")
        log = wait("desktop job cpu-probe exit=0", len(log))
        assert log.count("UEFI entry reached") == 1 and "panic" not in log.lower()
        print("concurrent ring3, preemption and fault recovery passed")
        return
    if boot is not None:
        # Use a normal kernel, a fresh writable disk and the real launcher.
        assert f"boots={boot} " in log
        assert "desktop: native window opened" not in log
        if boot == 1:
            wait("vfs sync wrote")
        keys("ctrl", "spc")
        time.sleep(.8)
        command("calculator")
        wait("desktop: native window opened calculator pid=")
        move(1550, 955)
        time.sleep(.8)
        before = patch(capture(f"boot-{boot}"), (720, 290))
        keys("ctrl", "alt", "t")
        time.sleep(.9)
        if boot == 1:
            command("ui edit calculator")
            command("write ui/apps/calculator/style.css")
        else:
            command("ui reset calculator")
        keys("ctrl", "w")
        time.sleep(.9)
        after = patch(capture(f"changed-{boot}"), (720, 290))
        assert after != before, "the visible design did not change"
        # Let an entire periodic writeback pass finish before stopping QEMU.
        time.sleep(6)
        log = read_serial(serial)
        assert "vfs sync wrote" in log and log.count("UEFI entry reached") == 1
        assert "panic" not in log.lower()
        return before, after

    order = re.findall(r"desktop: native window opened (\w+) pid=", log)
    assert len(order) == 6 and set(order) == APPS, order
    assert "native slot busy" not in log and "desktop job " not in log
    if not measure:
        assert re.search(r"gui parallel raster complete \([2-8] APs, \d+ bands\)", log)
    assert log.count("desktop: label updated updates ") >= 2
    assert "desktop: media image 1280x720" in log
    # The very first timing line precedes the initial disk writeback.
    # Keep pointer edges separate from provisioning a fresh guest.
    wait("vfs sync wrote")
    time.sleep(.6)
    positions = {}
    # Move the top window first so every title bar is reachable.
    for i in reversed(range(6)):
        # Reserve the wide top-right slot for the image viewer. Stage About
        # at the left edge to keep the centre of the cascade accessible.
        target = {"images": (1200, 68), "calculator": (1200, 533),
                  "settings": (360, 68), "files": (360, 533),
                  "monitor": (780, 533), "about": (0, 68)}[order[i]]
        positions[order[i]] = target
        photo = order[i] == "images"
        anchor = 200 if photo else 100
        move((580 if photo else 720) + 32 * i + anchor,
             (278 if photo else 290) + 28 * i + 22)
        button(True)
        move(target[0] + anchor, target[1] + 22)
        button(False)
    move(100, 90)
    button(True)
    move(880, 90)
    button(False)
    positions["about"] = (780, 68)
    print("windows", positions, flush=True)
    capture("arranged")
    if measure:
        if load:
            keys("ctrl", "alt", "t")
            time.sleep(.9)
            command("bg cpu-probe io; bg cpu-probe io")
            log = wait_for(serial, 15, lambda s: s.count("desktop: load cpu-probe pid=") >= 2,
                           "two concurrent file readers")
            keys("ctrl", "w")
            wait("desktop job terminal exit=0")
            time.sleep(.7)
            assert "desktop job cpu-probe exit=" not in log
        # Start on a fresh reporting interval so launcher, boot and arranging
        # windows are excluded. Use identical input for old and new kernels.
        def sample(label, step):
            previous = len(intervals(read_serial(serial)))
            log = wait_for(serial, 30, lambda s: len(intervals(s)) > previous,
                           "start of a fresh timing interval")
            number = len(intervals(log))
            start = time.monotonic()
            n = 0
            while time.monotonic() - start < 30:
                step(n)
                n += 1
                log = read_serial(serial)
                completed = intervals(log)
                if len(completed) > number:
                    line = completed[number].strip()
                    assert "input_samples=0 " not in line and "panic" not in log.lower(), line
                    print(f"{label} steps={n} {line}", flush=True)
                    budgets = re.findall(r"gui budget [^\r\n]+", log)
                    if budgets:
                        print(f"{label} {budgets[-1]}", flush=True)
                    return
            raise AssertionError(f"no completed timing interval during {label}")

        sx, sy = positions["settings"]
        before_drag = patch(capture("stationary"), (sx, sy))
        move(sx + 96, sy + 21)
        button(True)
        move(sx + 216, sy + 21)
        shifted = capture("shifted")
        assert patch(shifted, (sx, sy)) != before_drag, "window stayed in place"
        move(sx + 96, sy + 21)
        sample("drag", lambda i: move(sx + 96 + (60 - abs(i % 120 - 60)) * 2, sy + 21, .003))
        move(sx + 96, sy + 21)
        button(False)

        def toggle(i):
            offset = len(read_serial(serial))
            keys("d" if i % 2 else "l")
            wait("desktop: preference theme " + ("dark" if i % 2 else "light"), offset)
            time.sleep(.18)

        sample("theme", toggle)
        if load:
            log = read_serial(serial)
            assert "desktop job cpu-probe exit=" not in log, "I/O workload ended too early"
            assert "desktop: parallel file operations" in log, "no overlap of worker I/O"
            print("two file readers active across both samples")
        assert read_serial(serial).count("UEFI entry reached") == 1
        print("desktop measurement passed")
        return
    x, y = positions["calculator"]
    click(x + 96, y + 21)
    offset = len(read_serial(serial))
    keys("6")
    keys("shift", "8")
    keys("7")
    keys("ret")
    wait("desktop: label updated result 42", offset)
    move(1710, 910)
    dark = capture("desktop-dark")
    sx, sy = positions["settings"]
    click(sx + 90, sy + 23)
    keys("l")
    wait("desktop: preference theme light")
    move(1710, 910)
    light = capture("desktop-light")
    assert patch(dark, (x, y)) != patch(light, (x, y))
    keys("d")
    wait("desktop: preference theme dark")
    # The settings window closes, the monitor and calculator remain usable.
    offset = len(read_serial(serial))
    keys("ctrl", "w")
    wait("desktop job settings exit=0", offset)
    wait("desktop: label updated updates ", offset)
    keys("ctrl", "alt", "t")
    wait("desktop: workspace terminal pid=", offset)
    time.sleep(.6)
    # Move the terminal out of the calculator's bounds. Five native
    # windows remain, so this is the sixth cascading window.
    move(780, 432)
    button(True)
    move(1700 if x < 1120 else 135, 430)
    button(False)
    move(1630, 957)
    command("ui edit calculator")
    base = patch(capture("before-edit"), (x, y))
    command("write ui/apps/calculator/style.css invalid")
    assert patch(capture("invalid-edit"), (x, y)) == base
    # Empty CSS is legal and visibly switches to the OV01 defaults.
    command("write ui/apps/calculator/style.css")
    assert patch(capture("valid-edit"), (x, y)) != base
    command("ui reset calculator")
    assert patch(capture("restored"), (x, y)) == base
    command("lang en")
    wait("lang=en", offset)
    command("run hello")
    wait("app hello exited with code 0", offset)
    command("bg settings")
    wait("desktop: native window opened settings pid=", offset)
    capture("reopened")
    keys("ctrl", "w")
    time.sleep(.4)
    keys("ctrl", "w")
    time.sleep(.6)
    click(x + 96, y + 21)
    for key in ("c", "8", "minus", "3", "ret"):
        keys(key)
    wait("desktop: label updated result 5", offset)
    log = wait("2/16", offset)
    click(x + 224, y + 380)
    log = wait("desktop: clipboard bytes=1", offset)
    assert log.count("UEFI entry reached") == 1
    assert "exit=139" not in log and "panic" not in log.lower()
    capture("after")
    # Reach the full SDK panels via registered actions in both compact apps.
    fx, fy = positions["files"]
    click(fx + 96, fy + 21)
    keys("e")
    wait("desktop: SDK open explorer", offset)
    wait("desktop: workspace explorer pid=", offset)
    capture("explorer-panel")
    keys("ctrl", "w")
    time.sleep(.6)
    keys("ctrl", "alt", "t")
    time.sleep(.7)
    offset = len(read_serial(serial))
    command("bg settings")
    wait("desktop: native window opened settings pid=", offset)
    time.sleep(.6)
    keys("i")
    wait("desktop: SDK open settings", offset)
    log = wait("desktop: workspace preferences pid=", offset)
    capture("settings-panel")
    assert "panic" not in read_serial(serial).lower()
    print("\n".join(line for line in log.splitlines() if "gui timings" in line))
    print("parallel desktop passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--measure", action="store_true",
                      help="measure continuous window movement and repeated theme changes separately")
    mode.add_argument("--smp", action="store_true",
                      help="verify two cpu-probe processes on a normal kernel")
    mode.add_argument("--load", action="store_true",
                      help="measure with two concurrent 64 KiB readers, requires --load-smoke image")
    mode.add_argument("--persistence", action="store_true",
                        help="boot a normal kernel twice on the same disposable disk")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    def run(boot=None):
        with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            try:
                return exercise(Qmp(proc.stdout, proc.stdin), args.serial, args.output,
                                boot, args.smp, args.measure or args.load, args.load)
            finally:
                proc.terminate()

    if args.persistence:
        stock, personal = run(1)
        args.serial.rename(args.output / "serial-boot-1.log")
        restored, reset = run(2)
        assert restored == personal, "the personal design changed after reboot"
        assert reset == stock, "reset did not restore the original design"
        print("persistent desktop design passed")
    else:
        run()


if __name__ == "__main__":
    main()
