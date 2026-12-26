#!/usr/bin/env python3
"""Exercise both media processes on a fresh 1920x1080 desktop, normal kernel."""
import argparse
from array import array
import json
from pathlib import Path
import re
import runpy
import subprocess
import time

parallel = runpy.run_path(str(Path(__file__).with_name("qemu-parallel-ui.py")))
Qmp, wait_for = parallel["Qmp"], parallel["wait_for"]
read_serial, read_ppm = parallel["read_serial"], parallel["read_ppm"]
# AppKind::default_size, with one existing terminal on a 1920×1080 desktop.
# Exclude the window border and controls from every picture comparison.
VIDEO = (800, 496, (130, 72, 670, 345))
PHOTO = (892, 604, (186, 171, 706, 472))
SPEED = (571, 731, 635, 757)
VOLUME = (1140, 664, 1288, 690)
TIMELINE_Y = 708


def region(rgb, bounds):
    """Collect RGB in the half-open rectangle on the native scanout."""
    left, top, right, bottom = bounds
    return b"".join(rgb[(row * 1920 + left) * 3:(row * 1920 + right) * 3]
                    for row in range(top, bottom))


def paused_label(rgb):
    """The paused SDK player shows the decoded frame number and timestamp.

    In the stock layout the short seeking message ends before the timestamp
    band, whereas the playing codec line extends through the right band.
    Waiting for a paused label keeps a held reference frame during seeking
    from being mistaken for the settled result of a pause or step.
    """
    def ink(x):
        return sum(g > 100 for g in region(rgb, (x, 668, x + 22, 686))[1::3])
    return ink(874) > 18 and ink(937) < 5


def picture(rgb, width, height, bounds):
    """Crop inside the opaque picture, excluding title, controls and terminal."""
    x = (1920 - width) // 2 - 60 + 32
    y = (1080 - height) // 2 - 40 + 28
    left, top, right, bottom = bounds
    return region(rgb, (x + left, y + top, x + right, y + bottom))


def photo_menu(rgb):
    """Shift+F10 anchors the popup inside the lower-left of the photo."""
    return region(rgb, (494, 441, 697, 753))


def changed(a, b):
    """Count visibly changed RGB components, ignoring rounding noise."""
    assert a and len(a) == len(b)
    return sum(abs(x - y) > 8 for x, y in zip(a, b))


def sample_window(path, window=None):
    """Select the samples written by QEMU, never the host audio device."""
    with path.open("rb") as stream:
        header = stream.read(4096)
        assert header[:4] == b"RIFF" and header[8:12] == b"WAVE"
        offset = header.index(b"data", 36) + 8
        start, end = window if window else (offset, path.stat().st_size)
        start = max(offset, start + start % 2)
        stream.seek(start)
        data = stream.read(max(0, end - start))
    samples = array("h", data[:len(data) & ~1])
    import sys
    if sys.byteorder != "little":
        samples.byteswap()
    return samples


def check_wave(path, window=None):
    """Validate emulated line-out during playback, excluding desktop cues."""
    samples = sample_window(path, window)
    peak = max(map(abs, samples), default=0)
    audible = sum(abs(value) > 64 for value in samples)
    longest = quiet = 0
    for sample in samples:
        quiet = quiet + 1 if abs(sample) <= 4 else 0
        longest = max(longest, quiet)
    quiet_ms = longest * 1000 // (48_000 * 2)
    assert 128 < peak < 32767 and audible > 4800, (peak, audible, len(samples))
    print(f"AC97 capture peak={peak} audible_samples={audible} samples={len(samples)} "
          f"longest_quiet_ms={quiet_ms}")
    return dict(peak=peak, audible=audible, samples=len(samples), longest_quiet_ms=quiet_ms)


def check_cue(path, end):
    """On a fresh profile the startup chime must be brief and quiet."""
    samples = sample_window(path, (0, end))
    peak = max(map(abs, samples), default=0)
    active = [i for i, value in enumerate(samples) if abs(value) > 16]
    assert active and 64 < peak <= 1440, (peak, len(active))
    duration = (active[-1] - active[0] + 1) * 1000 // (48_000 * 2)
    assert 100 <= duration < 750, duration
    print(f"AC97 startup peak={peak} audible_ms={duration}")
    return dict(peak=peak, audible_ms=duration)


def timing_reports(serial_text):
    """Only count complete reports from the video process itself."""
    matches = re.findall(
        r"\[app\] video: stats (\d+)x(\d+) speed=([0-9.]+) ([0-9.]+) fps · (\d+) ms · "
        r"(\d+) / (\d+) · −(\d+)\r?\n", serial_text)
    return [dict(width=int(w), height=int(h), speed=float(speed), fps=float(fps),
                 max_interval_ms=int(gap), prepared=int(ready), sent=int(count), skipped=int(lost))
            for w, h, speed, fps, gap, ready, count, lost in matches]


def decoder_report(serial_text):
    """Console-mode timing covers the whole clip, independently of UI timers."""
    match = re.search(
        r"\[app\] video: decode frames=(\d+) samples=(\d+) us=(\d+) max_us=(\d+) fps=([0-9.]+)\r?\n",
        serial_text,
    )
    if not match:
        return None
    frames, samples, elapsed, longest, fps = match.groups()
    return dict(frames=int(frames), samples=int(samples), elapsed_us=int(elapsed),
                max_us=int(longest), fps=float(fps))


def wait_picture(name, capture, *, still=False, timeout=15, clock=time.monotonic, wait=time.sleep):
    """Wait for presentation, including completion of a still window's entrance.

    The surface log is emitted before presentation. A high-contrast previous
    window or a single transition frame is not a reference for the later
    exact pixel comparisons. Video has to be free to advance continuously.
    """
    deadline = clock() + timeout
    last = None
    matches = 0
    while clock() < deadline:
        frame = capture()
        if max(frame) - min(frame) > 80:
            matches = matches + 1 if frame == last else 1
            if not still or matches >= 3:
                return frame
            last = frame
        else:
            matches = 0
            last = None
        wait(.35)
    raise AssertionError(f"{name}: no stable picture" if still else f"{name}: empty picture")


def exercise(qmp, serial, out, audio=False, measure=False, decoder=False,
             controls=False, detail=False):
    def wait(marker, offset=0):
        return wait_for(serial, 45, lambda log: marker in log[offset:], marker)

    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.11)

    def command(line):
        for c in line:
            keys({" ": "spc", "-": "minus", "/": "slash", ".": "dot"}.get(c, c))
        keys("ret")

    def launch(name, options="", size="1280x720"):
        offset = len(read_serial(serial))
        command("bg " + name + options)
        wait(f"desktop: native window opened {name} pid=", offset)
        if name == "images":
            wait("desktop: media image " + size, offset)
        time.sleep(.9)

    def move(x, y):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(pos * 32767 / limit)}}
            for axis, pos, limit in (("x", x, 1920), ("y", y, 1080))])
        time.sleep(.18)

    def click(x, y, button="left", double=False):
        move(x, y)
        for down in (True, False) * (2 if double else 1):
            qmp.call("input-send-event", events=[
                {"type": "btn", "data": {"button": button, "down": down}}])
            time.sleep(.07 if double else .14)

    def close(name):
        offset = len(read_serial(serial))
        keys("ctrl", "w")
        wait(f"desktop job {name} exit=0", offset)
        time.sleep(.7)

    def capture(name, photo=False):
        parallel["helpers"]["check_panic"](read_serial(serial))
        path = (out / (name + ".ppm")).resolve()
        qmp.call("screendump", filename=str(path))
        width, height, rgb = read_ppm(path)
        assert (width, height) == (1920, 1080)
        return picture(rgb, *(PHOTO if photo else VIDEO))

    def first_picture(name, photo=False):
        return wait_picture(name, lambda: capture(name, photo), still=photo)

    def close_launcher(name):
        # Ctrl+Alt+T opens a shell-owned terminal, with no separate job PID.
        # Bring the terminal above the player even if its window is covered.
        keys("alt", "tab")
        time.sleep(.55)
        covered = capture(name + "-launcher", photo=name == "images")
        keys("alt", "f4")
        time.sleep(.7)
        visible = first_picture(name + "-revealed", photo=name == "images")
        assert changed(covered, visible) > len(visible) // 5, "launcher did not uncover media"

    def motion(name):
        first = first_picture(name)
        # A reference-frame seek may span several guest ticks on TCG.
        # Still require visible changes in the decoded movie itself.
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            time.sleep(.5)
            delta = changed(first, capture(name + "-moving"))
            if delta > len(first) // 200:
                print(name, delta, "changed components", flush=True)
                return
        raise AssertionError(f"{name}: no motion in the video surface")

    def volume(name, x):
        move(x, 677)
        for down in (True, False):
            qmp.call("input-send-event", events=[
                {"type": "btn", "data": {"button": "left", "down": down}}])
            time.sleep(.16)
        move(1480, 852)
        time.sleep(.5)
        capture(name)
        rgb = read_ppm(out / (name + ".ppm"))[2]
        return region(rgb, VOLUME)

    def speed_button(name):
        rgb = read_ppm(out / (name + ".ppm"))[2]
        return region(rgb, SPEED)

    def menu_region(name):
        return photo_menu(read_ppm(out / (name + ".ppm"))[2])

    def wait_reports(speed, count):
        log = wait_for(serial, 45, lambda text:
                       sum(r["speed"] == speed for r in timing_reports(text)) >= count,
                       f"{count} pacing samples at {speed}x")
        rows = [r for r in timing_reports(log) if r["speed"] == speed]
        assert all((r["width"], r["height"]) == (640, 360) for r in rows), rows
        assert all(r["fps"] > 0 and 0 <= r["prepared"] <= r["sent"] for r in rows), rows
        print("Video handoffs", rows, flush=True)

    def still(name):
        # Allow a final in-flight decode to reach the display.
        time.sleep(.5)
        first = capture(name)
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            time.sleep(.65)
            second = capture(name + "-stable")
            if first == second and paused_label(read_ppm(out / (name + "-stable.ppm"))[2]):
                return first
            first = second
        raise AssertionError(f"{name}: playback did not stop")

    log = wait("gui timings backend=gop")
    assert "boots=1 " in log, "use a fresh disposable disk"
    move(1480, 852)
    keys("ctrl", "alt", "t")
    time.sleep(.9)
    wave = out / "line-out.wav"
    startup_end = wave.stat().st_size if audio and measure else None
    launch("video", " --stats" if measure else "")
    if audio:
        wait("ac97 PCM queued")
    if measure:
        # QMP screendump itself can stop guest execution. Collect complete
        # intervals before taking any snapshots, separately for each speed.
        wait_reports(1, 3)
        keys("s")
        wait_reports(1.25, 2)
        for _ in range(5):
            keys("s")
    measured = timing_reports(read_serial(serial)) if measure else []
    if controls:
        # Confirm the background process is independent of its terminal.
        close_launcher("video")
        move(1480, 852)
        keys("s")
        time.sleep(.20)
    motion("video")
    keys("spc")
    paused = still("paused")
    initial_speed = speed_button("paused-stable")
    keys("s")
    assert still("faster") == paused, "speed key changed a paused frame"
    assert changed(initial_speed, speed_button("faster-stable")) > 15, "speed label did not change"
    if controls:
        click(1009, 375, "right")
        time.sleep(.42)
        menu = capture("context")
        assert changed(menu, paused) > 1500, "no video context menu"
        keys("esc")
        move(1480, 852)
        assert still("dismissed") == paused, "closed menu affected playback"
    for _ in range(5):
        keys("s")
    assert still("cycle") == paused and speed_button("cycle-stable") == initial_speed, "speed cycle"
    if controls:
        click(1009, 375, "right")
        click(1130, 615)  # seventh row, return to 1×
        move(1480, 852)
        assert still("normal") == paused, "menu changed a paused picture"
        assert changed(initial_speed, speed_button("normal-stable")) > 15, "menu speed reset"
        click(603, 744)  # speed button, 1× to 1.25×
        move(1480, 852)
        assert still("clicked") == paused, "speed button changed a paused picture"
        assert speed_button("clicked-stable") == initial_speed, "speed button did not advance"
    quiet = volume("quiet", 1165)
    loud = volume("loud", 1260)
    muted = volume("muted", 1063)  # speaker button
    assert changed(quiet, loud) > 50 and changed(loud, muted) > 50, "volume controls"
    keys("m")
    # Two 5s steps put the 8s demo at the start, regardless of boot speed.
    keys("left")
    keys("left")
    start = still("start")
    keys("dot")
    next_frame = still("one-frame")
    assert next_frame != start, "single-frame advance did not change the picture"
    keys("comma")
    assert still("frame-zero") == start, "previous frame was not restored"
    keys("right")
    forward = still("forward")
    assert changed(start, forward) > len(paused) // 200, "Right did not change the picture"
    keys("left")
    backward = still("backward")
    assert backward == start, "Left did not restore the first frame"
    # Halfway along the timeline, still paused. Exclude the controls from
    # the image comparison so the focus ring cannot count as a seek.
    move(755, TIMELINE_Y)
    for down in (True, False):
        qmp.call("input-send-event", events=[
            {"type": "btn", "data": {"button": "left", "down": down}}])
        time.sleep(.18)
        if down:
            move(932, TIMELINE_Y)
            assert capture("drag-preview") == backward, "drag decoded before release"
    move(1480, 852)
    middle = still("timeline")
    assert changed(start, middle) > len(start) // 200, "timeline drag did not seek"
    # A click on the picture itself resumes playback.
    move(900, 500)
    for down in (True, False):
        qmp.call("input-send-event", events=[
            {"type": "btn", "data": {"button": "left", "down": down}}])
        time.sleep(.12)
    move(1480, 852)
    time.sleep(.5)
    # The first queued buffer can belong to a system chime. Measure sound
    # exclusively between resume and close, away from button presses.
    start_audio = wave.stat().st_size if audio else 0
    motion("resumed")
    if audio:
        time.sleep(.65)
    window = (start_audio, wave.stat().st_size) if audio else None
    close("video")

    if controls:
        keys("ctrl", "alt", "t")
        time.sleep(.9)
    launch("images")
    if controls:
        close_launcher("images")
        move(1480, 852)
        time.sleep(.5)
    photo = first_picture("images", photo=True)
    time.sleep(.6)
    assert capture("images-stable", photo=True) == photo, "unexpected change in still image"
    if controls:
        mark = len(read_serial(serial))
        keys("spc")
        wait("desktop: media image 640x360", mark)
        time.sleep(.65)
        enlarged = capture("images-zoom", photo=True)
        assert changed(photo, enlarged) > len(photo) // 20, "zoom failed"
        keys("shift", "f10")
        time.sleep(.45)
        capture("images-menu", photo=True)
        before = menu_region("images-zoom")
        assert changed(before, menu_region("images-menu")) > 1500, "image keyboard popup"
        keys("esc")
        mark = len(read_serial(serial))
        click(900, 500, double=True)
        move(1480, 852)
        wait("desktop: media image 1280x720", mark)
        time.sleep(.55)
        assert capture("images-fit", photo=True) == photo, "fit failed to restore the image"
        # The popup covers the picture. Compare the same fitted view both times.
        assert changed(menu_region("images"), menu_region("images-fit")) < 1500, "menu still visible"
    close("images")
    if controls and (detail or decoder):
        keys("ctrl", "alt", "t")
        time.sleep(.9)
    if detail:
        # The fixture produced by media_probe.py has alternating one-pixel
        # columns. Check the actual presentation, not only the frame size.
        def probe_row(name):
            capture(name, photo=True)
            rgb = read_ppm(out / (name + ".ppm"))[2]
            start = (540 * 1920 + 810) * 3
            return rgb[start:start + 250 * 3:3]

        launch("images", " --zoom 4 /pkg/probe.png", size="640x360")
        stripe = probe_row("source-columns")
        contrast = sum(abs(a-b) for a,b in zip(stripe,stripe[1:])) // (len(stripe)-1)
        assert contrast > 200, ("lost original columns", contrast)
        mark = len(read_serial(serial))
        keys("spc")
        wait("desktop: media image 1280x720", mark)
        time.sleep(.65)
        avg = probe_row("area-average")
        assert all(abs(v - 128) <= 2 for v in avg), ("aliased photo", min(avg), max(avg))
        print(f"2560x1440 photo contrast at 4x={contrast}, fitted levels={min(avg)}..{max(avg)}")
        close("images")
    if decoder:
        command("run video --stats")
        log = wait_for(serial, 45, decoder_report, "console video benchmark")
        stats = decoder_report(log)
        assert stats["frames"] == 240 and stats["samples"] == 192000, stats
        assert stats["fps"] > 0 and 0 < stats["max_us"] <= stats["elapsed_us"], stats
        print("Video decoding", stats, flush=True)
        wait("app video exited with code 0")
        time.sleep(.45)
        capture("decoder")
    log = read_serial(serial)
    assert log.count("UEFI entry reached") == 1
    assert "exit=139" not in log and "panic" not in log.lower()
    print("media windows, motion, pause, seek, resume and clean exits passed")
    return window, startup_end, measured


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--audio", action="store_true", help="add AC97 and verify its WAV output")
    parser.add_argument("--measure", action="store_true", help="verify clock, frame handoffs and system cue")
    parser.add_argument("--decoder", action="store_true", help="also benchmark console playback")
    parser.add_argument("--controls", action="store_true", help="also close the launcher and test the popup")
    parser.add_argument("--detail", action="store_true", help="check the 2560x1440 PNG from media_probe.py")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    wave = args.output / "line-out.wav"
    if args.audio:
        args.qemu.extend(["-audiodev", f"wav,id=media,path={wave},out.frequency=48000",
                          "-device", "AC97,audiodev=media"])
    with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          creationflags=getattr(subprocess, "BELOW_NORMAL_PRIORITY_CLASS", 0)) as proc:
        try:
            qmp = Qmp(proc.stdout, proc.stdin)
            window, startup_end, measured = exercise(
                qmp, args.serial, args.output, args.audio, args.measure, args.decoder, args.controls, args.detail)
            summary = dict(handoffs=measured)
            if args.decoder:
                summary["decoder"] = decoder_report(read_serial(args.serial))
            if args.audio:
                qmp.call("quit")
                proc.wait(timeout=10)
                summary["playback"] = check_wave(wave, window)
                if args.measure:
                    summary["startup"] = check_cue(wave, startup_end)
            (args.output / "result.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
        finally:
            proc.terminate()


if __name__ == "__main__":
    main()
