"""QEMU proof that DND retains a captured region in history and hides the toast."""
import argparse
import json
import pathlib
import re
import runpy
import subprocess
import time

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--gui-smoke", required=True)
p.add_argument("--out", type=pathlib.Path, required=True)
p.add_argument("--save-verifier", type=pathlib.Path, help="fixed-path disk verifier")
p.add_argument("--save-disk", type=pathlib.Path, help="disposable test disk")
p.add_argument("--assert-preview", action="store_true", help="verify read-only Open, close actions and release gating")
p.add_argument("--assert-live-readonly", action="store_true", help="verify Live has no save action")
p.add_argument("--large", action="store_true", help="capture a region near 960×540 larger than 1 MiB in RGB")
p.add_argument("--boot-timeout", type=int, default=90, help="boot deadline in seconds")
p.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
a = p.parse_args()
if bool(a.save_verifier) != bool(a.save_disk):
    p.error("--save-verifier and --save-disk must be given together")
if a.large and not (a.save_verifier or (a.assert_live_readonly and a.assert_preview)):
    p.error("--large requires save verification or a Live read-only preview")
if a.save_verifier and a.assert_live_readonly:
    p.error("normal save verification and Live read-only verification are separate modes")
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
        h["wait_ready"](serial, "software", a.boot_timeout)
        assert "pointer = virtio-tablet" in log()
        if a.assert_live_readonly:
            assert "live USB (internal storage disabled; verified USB profile only)" in log()

        def step():
            if a.save_verifier or a.assert_live_readonly or a.assert_preview:
                # The positive/negative save and pixel assertions below verify
                # delivery; do not delay each event by a full stats interval.
                time.sleep(1.2)
            else:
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

        def key(code, down):
            q.call("input-send-event", events=[
                {"type": "key", "data": {"key": {"type": "qcode", "data": code},
                                         "down": down}}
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

        def anchor(frame):
            # The left tile on the second row stays visible through history
            # changes and is below the welcome toast on a fresh boot.
            return roi(frame, 1590, 175, 122, 59)

        def quiet_tile(frame):
            # Exclude the pointer at (1822, 130) from the comparison.
            return roi(frame, 1748, 118, 53, 35)

        def history(frame):
            return roi(frame, 1590, 344, 290, 67)

        def settled(label, ready, timeout=35):
            # Two consecutive screendumps may capture the same half-painted
            # panel under TCG. Wait for the guest's own compositor first.
            move(1410, 846)
            h["wait_for_gui_cycles"](serial, count=2, timeout=80)
            previous = None
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                frame = shot(label)
                if ready(frame):
                    sample = anchor(frame) + quiet_tile(frame) + history(frame)
                    if previous is not None and delta(previous, sample) < .005:
                        return frame
                    previous = sample
                else:
                    previous = None
                time.sleep(.22)
            raise TimeoutError(f"interrupted transition or stale frame: {label}")

        def capture(number):
            move(455, 368)
            step()
            q.call("send-key", keys=[{"type":"qcode","data":k} for k in ("ctrl","shift","f12")],
                   **{"hold-time":140})
            until(lambda: log().count("screenshot preview armed")==number, "selection armed")
            if (a.save_verifier or a.assert_preview) and number == 2:
                shot("frozen-second")
            mouse(True)
            time.sleep(.55)
            large = a.large and number == 2
            end = (1415, 908) if large else (762, 575)
            move(*end)
            time.sleep(.55)
            if large:
                shot("large-selection")
            mouse(False)
            until(lambda: log().count("screenshot pilot clipboard notice queued")==number,
                  "successful clipboard selection and notice")
            frames = []
            for i in range(7):
                frames.append(shot(f"post-{number}-{i}"))
                time.sleep(.12)
            return frames

        closed = settled("closed", lambda _: True)
        click(1888, 21)  # open center
        center_before = settled("center-before", lambda f: delta(anchor(f), anchor(closed)) > .25
                                and delta(history(f), history(closed)) > .25)

        def is_open(frame):
            return delta(anchor(frame), anchor(center_before)) < .035

        def is_closed(frame):
            return delta(anchor(frame), anchor(closed)) < .035

        click(1822, 130) # enable DND, tile at upper right
        center_dnd = settled("center-dnd", lambda f: is_open(f)
                             and delta(quiet_tile(center_before), quiet_tile(f)) > .1)
        click(1100, 250) # close center
        move(455, 368)
        step()
        quiet_before = toast(settled("quiet-before", is_closed))
        quiet_delta = max(delta(quiet_before, toast(f)) for f in capture(1))
        assert quiet_delta < .01, quiet_delta
        click(1888, 21)
        quiet_history = settled("quiet-history", lambda f: is_open(f)
                                and delta(quiet_tile(f), quiet_tile(center_dnd)) < .08
                                and delta(history(center_dnd), history(f)) > .04)
        click(1822, 130) # disable DND
        settled("center-normal", lambda f: is_open(f)
                and delta(quiet_tile(f), quiet_tile(center_before)) < .08)
        click(1100, 250)
        move(455, 368)
        step()
        ordinary_before = toast(settled("ordinary-before", is_closed))
        ordinary_delta = max(delta(ordinary_before, toast(f)) for f in capture(2))
        assert ordinary_delta > .07, ordinary_delta
        assert log().count("screenshot pilot copied PNG to memory") == 2
        assert "screenshot pilot saved" not in log()
        result = {
            "quiet_toast_region_change":quiet_delta,
            "regular_toast_region_change":ordinary_delta,
            "copied":2,
            "history_row_change": delta(history(center_dnd), history(quiet_history)),
            "history_tile_change": delta(anchor(center_dnd), anchor(quiet_history)),
        }
        selected = re.findall(r"screenshot preview selected (\d+)x(\d+)", log())
        assert len(selected) == 2, selected
        sw, sh = map(int, selected[-1])
        if a.large:
            assert 950 <= sw <= 970 and 530 <= sh <= 550, (sw, sh)
        else:
            assert 300 <= sw <= 315 and 200 <= sh <= 215, (sw, sh)
        result["source_size"] = [sw, sh]
        paired_actions = bool(a.assert_preview and a.save_verifier)
        action_y = 422 if paired_actions else 369
        if a.assert_preview:
            click(1888, 21)
            # With both pilots, Open is the left action and Save the right.
            open_x = 1760 if a.save_verifier else 1868
            before_open = settled("before-open", is_open)
            click(open_x, action_y)
            until(lambda: log().count("screenshot viewer opened")==1, "open newest capture")
            viewed = shot("viewer-open")
            size = re.findall(r"screenshot viewer opened (\d+)x(\d+)", log())[-1]
            w, height = map(int, size)
            expected = (sw, sh)
            if a.large:
                expected = (512, sh * 512 // sw) if 512 * sh <= 288 * sw else (sw * 288 // sh, 288)
            assert (w, height) == expected, (size, expected)
            left, top = (1920 - w)//2, (1080 - (height + 44))//2 + 36
            frozen_w, frozen_h, frozen = h["read_ppm"](a.out / "frozen-second.ppm")
            assert (frozen_w, frozen_h) == (1920, 1080)
            photo = roi(viewed, left + 12, top + 12, w - 24, height - 24, step=6)
            # The thumbnail samples the centre of each destination pixel.
            cols = [(2*x + 1) * sw // (2*w) for x in range(12, w - 12, 6)]
            rows = [(2*y + 1) * sh // (2*height) for y in range(12, height - 12, 6)]
            offsets = [(y * frozen_w + x) * 3 for y in rows for x in cols]

            def preview_match(x0, y0):
                base = (y0 * frozen_w + x0) * 3
                samples = b"".join(frozen[base+i:base+i+3] for i in offsets)
                assert len(samples) == len(photo)
                return sum(x == y for x, y in zip(photo, samples)) / len(photo)

            best = max(preview_match(x0, y0) for x0 in range(451, 461) for y0 in range(364, 374))
            assert best >= .97, best
            assert delta(roi(before_open, left, top, w, height), roi(viewed, left, top, w, height)) > .1
            q.call("send-key", keys=[{"type":"qcode","data":k} for k in ("alt","shift")], **{"hold-time":140})
            step()
            assert "keyboard layout active=" not in log()
            q.call("send-key", keys=[{"type":"qcode","data":"esc"}], **{"hold-time":160})
            until(lambda: log().count("screenshot viewer closed")==1, "Escape closes viewer")
            assert roi(shot("viewer-escape"), left, top, w, height) == roi(before_open, left, top, w, height)
            # The same open action still works: Escape did not close the
            # underlying notification center and the capture was not consumed.
            click(open_x, action_y)
            until(lambda: log().count("screenshot viewer opened")==2, "reopen after Escape")
            close_x = (1920 - max(w, 16) - 16)//2 + max(w, 16)
            close_y = (1080 - (height + 44))//2 + 16
            move(close_x, close_y)
            step()
            mouse(True)
            step()
            move(close_x + 45, close_y + 5)
            step()
            mouse(False)
            step()
            assert log().count("screenshot viewer closed") == 1, "drag-off closed the viewer"
            assert roi(shot("viewer-cancel-close"), left, top, w, height) == roi(viewed, left, top, w, height)
            click(close_x, close_y)
            until(lambda: log().count("screenshot viewer closed")==2, "button closes viewer")
            assert roi(shot("viewer-button"), left, top, w, height) == roi(before_open, left, top, w, height)
            assert log().count("screenshot pilot copied PNG to memory") == 2
            assert "screenshot notice saved" not in log(), "opening must not save"
            click(open_x, action_y)
            until(lambda: log().count("screenshot viewer opened")==3, "reopen for keyboard")
            q.call("send-key", keys=[{"type":"qcode","data":k} for k in ("ctrl","ret")], **{"hold-time":160})
            step()
            assert log().count("screenshot viewer closed") == 2, "modified Enter closed the viewer"
            # Hold the mouse away from both the panel and the notice Open
            # action. Releasing either input alone must not dismiss the modal.
            move(110, 180)
            step()
            mouse(True)
            step()
            key("ret", True)
            step()
            assert log().count("screenshot viewer closed") == 2, "Enter keydown closed the viewer"
            assert roi(shot("viewer-enter-held"), left, top, w, height) == roi(viewed, left, top, w, height)
            key("ret", False)
            step()
            assert log().count("screenshot viewer closed") == 2, "Enter release ignored held mouse"
            assert roi(shot("viewer-mouse-held"), left, top, w, height) == roi(viewed, left, top, w, height)
            mouse(False)
            until(lambda: log().count("screenshot viewer closed")==3, "plain Enter closes once all input is released")
            assert roi(shot("viewer-enter"), left, top, w, height) == roi(before_open, left, top, w, height)
            assert "screenshot notice saved" not in log()
            result["viewer_enter_closes_and_modified_enter_is_ignored"] = True
            result["viewer_waits_for_key_and_pointer_release"] = True
            result["viewer_drag_off_cancels_close"] = True
            result["viewer_source_byte_match"] = best
            result["viewer_closes_without_losing_backing_pixels"] = True
            print("SCREENSHOT_VIEWER_QEMU_PASS")
        if a.save_verifier:
            marker = "screenshot notice saved to RAM:"
            assert marker not in log(), "a crop must not save automatically"
            if not a.assert_preview:
                click(1888, 21)
            settled("save-action", is_open)
            # The second row refers to the replaced clipboard entry.
            click(1868, 473 if paired_actions else 441)
            assert marker not in log(), "old notice saved another capture"
            previous = h["disk_sync_count"](serial)
            click(1868, action_y)
            until(lambda: log().count(marker) == 1, "explicit screenshot save")
            h["wait_for_disk_sync"](serial, previous)
            result["explicit_save"] = True
            if a.assert_preview:
                assert log().count("screenshot viewer opened") == 3, "Save reopened the viewer"
                result["open_then_save_separate_actions"] = True
        if a.assert_live_readonly:
            if not a.assert_preview:
                click(1888, 21)
            before = settled("live-history", is_open)
            # Preview already checked that the only right-hand action is
            # Open. Dismiss through the body, never click Open a fourth time.
            click(1650 if a.assert_preview else 1868, 369)
            after = settled("live-dismissed", lambda f: is_open(f) and
                            delta(roi(before, 1594, 428, 171, 42),
                                  roi(f, 1594, 428, 171, 42)) > .08)
            # Both screenshot notices have the same first-row text. Check
            # the second row, which becomes the older welcome notification.
            assert delta(roi(before, 1594, 428, 171, 42),
                         roi(after, 1594, 428, 171, 42)) > .08, "live notice stayed in place"
            assert not any(marker in log() for marker in (
                "screenshot notice saved", "screenshot notice save rejected",
                "driver ahci-storage bound", "vfs sync wrote", "orbitafs medium=",
                "PANIC:", "Exception Type"))
            result["live_click_dismissed_without_save"] = True
            print("SCREENSHOT_LIVE_READONLY_QEMU_PASS")
        (a.out/"result.json").write_text(json.dumps(result, indent=2)+"\n")
        print("DND QEMU ROI CHECK PASS")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
        stderr.close()

if a.save_verifier:
    png = subprocess.check_output([str(a.save_verifier), "read-screenshot-notice-proof", str(a.save_disk)])
    decode = runpy.run_path(str(pathlib.Path(__file__).with_name("verify-screenshot-crop.py")))["png"]
    width, height, payload = decode(png)
    assert (width, height) == (sw, sh), "save must preserve the full selection"
    assert len(png) <= 6 * 1024 * 1024
    if a.large:
        assert len(payload) > 1024 * 1024 and len(png) < len(payload), "expected compressed desktop"
    stride = 3 * width
    frame_w, frame_h, frozen = h["read_ppm"](a.out / "frozen-second.ppm")
    assert (frame_w, frame_h) == (1920, 1080)
    # QMP absolute pointer positions are rounded. Crosshair overlay touches
    # only the top-left edge of the frame; compare every interior RGB byte.
    def matches(left, top):
        for y in range(12, height - 12):
            start = y * stride + 12 * 3
            other = ((y + top) * frame_w + left + 12) * 3
            length = (width - 24) * 3
            if payload[start:start + length] != frozen[other:other + length]:
                return False
        return True
    assert any(matches(x, y) for x in range(452, 458) for y in range(365, 371)), "saved crop differs"
    (a.out / "notice-saved.png").write_bytes(png)
    result["saved_png_bytes"] = len(png)
    result["saved_rgb_bytes"] = len(payload)
    (a.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print("SCREENSHOT_NOTICE_SAVE_QEMU_PASS")
