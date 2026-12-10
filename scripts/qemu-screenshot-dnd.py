"""Manual QEMU proof: DND retains the screenshot in history but hides its toast."""
import argparse
import json
import pathlib
import runpy
import subprocess
import time

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--gui-smoke", required=True)
p.add_argument("--out", type=pathlib.Path, required=True)
p.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
a = p.parse_args()
a.out.mkdir(parents=True, exist_ok=True)
serial = a.out / "serial.log"
assert not serial.exists(), "fresh serial log required"
h = runpy.run_path(a.gui_smoke)
log = lambda: serial.read_text(errors="replace") if serial.exists() else ""
cmd = [x.replace("{serial}", str(serial)) for x in a.qemu]
stderr = (a.out / "qemu.stderr").open("wb")

def until(check, context, sec=20):
    end = time.monotonic() + sec
    while time.monotonic() < end:
        if check():
            return
        time.sleep(.06)
    raise TimeoutError(context)

with subprocess.Popen([*cmd, "-qmp", "stdio"], stdin=subprocess.PIPE,
                      stdout=subprocess.PIPE, stderr=stderr) as proc:
    try:
        q = h["Qmp"](proc.stdout, proc.stdin)
        h["wait_ready"](serial, "software", 90)
        assert "pointer = virtio-tablet" in log()

        def step():
            h["wait_for_gui_cycles"](serial, count=1, timeout=30)

        def move(x, y):
            q.call("input-send-event", events=[
                {"type": "abs", "data": {"axis": axis, "value": round(v * 32767 / n)}}
                for axis, v, n in (("x", x, 1920), ("y", y, 1080))
            ])

        def mouse(down):
            q.call("input-send-event", events=[
                {"type": "btn", "data": {"button": "left", "down": down}}
            ])

        def click(x, y):
            move(x, y)
            step()
            mouse(True)
            step()
            mouse(False)
            step()

        def shot(label):
            path = a.out / (label + ".ppm")
            q.call("screendump", filename=str(path))
            w, height, raw = h["read_ppm"](path)
            assert (w, height) == (1920,1080)
            return raw

        def roi(raster, x, y, w, height, step=3):
            return b"".join(raster[(row*1920+col)*3:(row*1920+col)*3+3]
                            for row in range(y, y+height, step)
                            for col in range(x, x+w, step))

        def delta(old, new):
            return sum(abs(x-y) > 20 for x,y in zip(old,new)) / len(old)

        def toast(frame):
            return roi(frame, 1580, 55, 310, 60)

        def capture(number):
            move(455, 368)
            step()
            q.call("send-key", keys=[{"type":"qcode","data":k} for k in ("ctrl","shift","f12")],
                   **{"hold-time":140})
            until(lambda: log().count("screenshot preview armed")==number, "selection armed")
            mouse(True)
            time.sleep(.55)
            move(762, 575)
            time.sleep(.55)
            mouse(False)
            until(lambda: log().count("screenshot pilot clipboard notice queued")==number,
                  "successful clipboard selection and notice")
            frames = []
            for i in range(7):
                frames.append(shot(f"post-{number}-{i}"))
                time.sleep(.12)
            return frames

        click(1888, 21)  # open center
        center_before = shot("center-before")
        click(1822, 130) # enable DND, tile at upper right
        center_dnd = shot("center-dnd")
        assert delta(roi(center_before, 1748, 106, 130, 46),
                     roi(center_dnd, 1748, 106, 130, 46)) > .1, "DND tile did not change"
        click(1100, 250) # close center
        move(455, 368)
        step()
        quiet_before = toast(shot("quiet-before"))
        quiet_delta = max(delta(quiet_before, toast(f)) for f in capture(1))
        assert quiet_delta < .01, quiet_delta
        click(1888, 21)
        quiet_history = shot("quiet-history")
        assert delta(roi(center_dnd, 1590, 260, 290, 67),
                     roi(quiet_history, 1590, 260, 290, 67)) > .04, "no history change"
        click(1822, 130) # disable DND
        click(1100, 250)
        move(455, 368)
        step()
        ordinary_before = toast(shot("ordinary-before"))
        ordinary_delta = max(delta(ordinary_before, toast(f)) for f in capture(2))
        assert ordinary_delta > .07, ordinary_delta
        assert log().count("screenshot pilot copied PNG to memory") == 2
        assert "screenshot pilot saved" not in log()
        (a.out/"result.json").write_text(json.dumps({
            "quiet_toast_region_change":quiet_delta,
            "regular_toast_region_change":ordinary_delta,
            "copied":2,
            "require_manual_history_check":True,
        }, indent=2)+"\n")
        print("DND QEMU ROI CHECK PASS")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
        stderr.close()
