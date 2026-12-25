"""Manual QEMU proof: DND retains the screenshot in history but hides its toast."""
import argparse
import json
import pathlib
import re
import runpy
import subprocess
import time
import struct
import zlib

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--gui-smoke", required=True)
p.add_argument("--out", type=pathlib.Path, required=True)
p.add_argument("--save-verifier", type=pathlib.Path, help="fixed-path disk verifier")
p.add_argument("--save-disk", type=pathlib.Path, help="disposable test disk")
p.add_argument("--assert-cancel", action="store_true", help="verify Escape cancels a dragged region before copying")
p.add_argument("--assert-preview", action="store_true", help="verify read-only Open, close actions and release gating")
p.add_argument("--assert-notice-keyboard", action="store_true", help="use real Tab/Enter for visible Open and Save buttons")
p.add_argument("--assert-live-readonly", action="store_true", help="verify Live has no save action")
p.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
a = p.parse_args()
if bool(a.save_verifier) != bool(a.save_disk):
    p.error("--save-verifier and --save-disk must be given together")
if a.save_verifier and a.assert_live_readonly:
    p.error("normal save verification and Live read-only verification are separate modes")
if a.assert_notice_keyboard and not (a.assert_preview and a.save_verifier):
    p.error("keyboard proof requires both normal preview and save verifier")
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

        def arm():
            before = log().count("screenshot preview armed")
            q.call("send-key", keys=[{"type":"qcode","data":k} for k in ("ctrl","shift","f12")],
                   **{"hold-time":140})
            until(lambda: log().count("screenshot preview armed") == before + 1, "selection armed")

        if a.assert_cancel:
            # The ordinary pointer reappears at the end point after release.
            # Compare the same cursor position, not a different cursor image.
            move(762, 575)
            step()
            before_frame = shot("cancel-baseline")
            move(455, 368)
            step()
            before = log()
            arm()
            mouse(True)
            step()
            move(762, 575)
            step()
            selecting = shot("cancel-dragging")
            assert delta(roi(before_frame, 453, 366, 312, 214, step=1),
                         roi(selecting, 453, 366, 312, 214, step=1)) > .003, "no drag overlay"
            q.call("send-key", keys=[{"type":"qcode","data":"esc"}], **{"hold-time":160})
            until(lambda: log().count("screenshot preview cancelled") ==
                  before.count("screenshot preview cancelled") + 1, "Escape cancelled the region")
            baseline_region = roi(before_frame, 453, 366, 312, 214, step=1)
            step()
            held_region = roi(shot("cancel-button-still-down"), 453, 366, 312, 214, step=1)
            assert delta(baseline_region, held_region) < .003, "Escape did not clear overlay before release"
            mouse(False)
            step()
            after = log()
            for mark in ("screenshot preview selected", "screenshot pilot copied PNG to memory",
                         "screenshot pilot clipboard notice queued", "screenshot pilot saved"):
                assert after.count(mark) == before.count(mark), f"cancel emitted {mark}"
            restored_region = roi(shot("cancel-restored"), 453, 366, 312, 214, step=1)
            assert delta(baseline_region, restored_region) < .003, "release after Escape restored overlay"

        def capture(number):
            move(455, 368)
            step()
            arm()
            if (a.save_verifier or a.assert_preview) and number == 2:
                shot("frozen-second")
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
        assert delta(roi(center_dnd, 1590, 344, 290, 67),
                     roi(quiet_history, 1590, 344, 290, 67)) > .04, "no history change"
        click(1822, 130) # disable DND
        click(1100, 250)
        move(455, 368)
        step()
        ordinary_before = toast(shot("ordinary-before"))
        ordinary_delta = max(delta(ordinary_before, toast(f)) for f in capture(2))
        assert ordinary_delta > .07, ordinary_delta
        assert log().count("screenshot pilot copied PNG to memory") == 2
        assert "screenshot pilot saved" not in log()
        result = {
            "quiet_toast_region_change":quiet_delta,
            "regular_toast_region_change":ordinary_delta,
            "copied":2,
            "escape_cancelled_without_copy":a.assert_cancel,
            "require_manual_history_check":True,
        }
        paired_actions = bool(a.assert_preview and a.save_verifier)
        action_y = 422 if paired_actions else 369
        if a.assert_preview:
            click(1888, 21)
            # With both pilots, Open is the left action and Save the right.
            open_x = 1760 if a.save_verifier else 1868
            before_open = shot("before-open")
            if a.assert_notice_keyboard:
                q.call("send-key", keys=[{"type":"qcode","data":"ret"}], **{"hold-time":140})
                step()
                assert "screenshot viewer opened" not in log(), "Enter before focus opened viewer"
                key("tab", True)
                step()
                key("tab", False)
                step()
                focused = shot("notice-keyboard-open-focus")
                assert delta(roi(before_open, open_x-46, action_y-16, 92, 32, step=1),
                             roi(focused, open_x-46, action_y-16, 92, 32, step=1)) > .003
                q.call("send-key", keys=[{"type":"qcode","data":k} for k in ("ctrl","ret")],
                       **{"hold-time":160})
                step()
                assert "screenshot viewer opened" not in log()
                key("ret", True)
                step()
                assert "screenshot viewer opened" not in log()
                key("ret", False)
            else:
                click(open_x, action_y)
            until(lambda: log().count("screenshot viewer opened")==1, "open newest capture")
            viewed = shot("viewer-open")
            size = re.findall(r"screenshot viewer opened (\d+)x(\d+)", log())[-1]
            w, height = map(int, size)
            assert 290 <= w <= 325 and 190 <= height <= 225, size
            left, top = (1920 - w)//2, (1080 - (height + 44))//2 + 36
            frozen_w, frozen_h, frozen = h["read_ppm"](a.out / "frozen-second.ppm")
            assert (frozen_w, frozen_h) == (1920, 1080)
            photo = roi(viewed, left + 12, top + 12, w - 24, height - 24, step=6)
            best = max(sum(x == y for x,y in zip(photo, roi(frozen, x0 + 12, y0 + 12, w - 24, height - 24, step=6))) / len(photo)
                       for x0 in range(451, 461) for y0 in range(364, 374))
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
            # The pointer at the close control can overlap the upper-right
            # corner of this exact pixel region. Move it away before comparing
            # the entire restored backing area; do not exclude those pixels.
            move(110, 180)
            step()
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
            shot("save-action")
            # The second row refers to the replaced clipboard entry.
            click(1868, 473 if paired_actions else 441)
            assert marker not in log(), "old notice saved another capture"
            previous = h["disk_sync_count"](serial)
            if a.assert_notice_keyboard:
                before_keyboard_save = shot("before-keyboard-save")
                key("tab", True)
                step()
                key("tab", False)
                step()
                after_first_tab = shot("notice-keyboard-open-again")
                key("tab", True)
                step()
                key("tab", False)
                step()
                focused = shot("notice-keyboard-save-focus")
                assert delta(roi(after_first_tab, 1820, action_y-16, 90, 32, step=1),
                             roi(focused, 1820, action_y-16, 90, 32, step=1)) > .003
                q.call("send-key", keys=[{"type":"qcode","data":k} for k in ("ctrl","ret")],
                       **{"hold-time":160})
                step()
                assert marker not in log(), "modified Enter saved the capture"
                assert delta(roi(before_keyboard_save, 1820, action_y-16, 90, 32, step=1),
                             roi(focused, 1820, action_y-16, 90, 32, step=1)) > .003
                key("ret", True)
                step()
                assert marker not in log()
                key("ret", False)
            else:
                click(1868, action_y)
            until(lambda: log().count(marker) == 1, "explicit screenshot save")
            if a.assert_notice_keyboard:
                result["notice_keyboard_visible_open_and_save_release"] = True
            h["wait_for_disk_sync"](serial, previous)
            result["explicit_save"] = True
            if a.assert_preview:
                assert log().count("screenshot viewer opened") == 3, "Save reopened the viewer"
                result["open_then_save_separate_actions"] = True
        if a.assert_live_readonly:
            click(1888, 21)
            before = shot("live-history")
            # The same coordinate activates Save in the ordinary pilot. In
            # Live USB it is part of the ordinary dismissible notice row.
            click(1868, 369)
            after = shot("live-dismissed")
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
    width, height = struct.unpack_from(">II", png, 16)
    assert png[24:29] == bytes([8, 2, 0, 0, 0]), "expected RGB8, filter method 0"
    at, blocks = 8, []
    while at < len(png):
        size, kind = struct.unpack_from(">I4s", png, at)
        data = png[at + 8:at + 8 + size]
        assert zlib.crc32(kind + data) == struct.unpack_from(">I", png, at + 8 + size)[0]
        if kind == b"IDAT":
            blocks.append(data)
        at += size + 12
    assert at == len(png)
    payload = zlib.decompress(b"".join(blocks))
    stride = 3 * width + 1
    assert len(payload) == height * stride and all(payload[i] == 0 for i in range(0, len(payload), stride))
    assert 300 <= width <= 315 and 200 <= height <= 215, (width, height)
    frame_w, frame_h, frozen = h["read_ppm"](a.out / "frozen-second.ppm")
    assert (frame_w, frame_h) == (1920, 1080)
    # QMP absolute pointer positions are rounded. Crosshair overlay touches
    # only the top-left edge of the frame; compare every interior RGB byte.
    def matches(left, top):
        for y in range(12, height - 12):
            start = y * stride + 1 + 12 * 3
            other = ((y + top) * frame_w + left + 12) * 3
            length = (width - 24) * 3
            if payload[start:start + length] != frozen[other:other + length]:
                return False
        return True
    assert any(matches(x, y) for x in range(452, 458) for y in range(365, 371)), "saved crop differs"
    (a.out / "notice-saved.png").write_bytes(png)
    print("SCREENSHOT_NOTICE_SAVE_QEMU_PASS")
