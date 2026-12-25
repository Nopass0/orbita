#!/usr/bin/env python3
"""Exercise audio-only decoding, the mixer and Home on a disposable OrbitaFS image.

Only the non-musical chart and Spiral test signals shipped with the repository
are used. QEMU emits temporary PCM to a file, never to host speakers.
"""
from pathlib import Path
import runpy

from PIL import Image

from gui_fixture import actions, arguments, gui, run

HERE = Path(__file__).resolve().parent
mobile = runpy.run_path(str(HERE / "qemu-mobile.py"))
audio_windows = runpy.run_path(str(HERE / "qemu-hls.py"))["audio_windows"]


def verify_cover(data, name, x, y, side):
    """Compare interior block means with the original square crop.

    Ignore the rounded corners, glass rim and a few pixels of animation.
    Sizes are in the 480x1040 portrait coordinate space.
    """
    def sample(frame, x, y, edge):
        area = (x + .1 * edge, y + .1 * edge, x + .9 * edge, y + .9 * edge)
        return frame.crop(tuple(map(round, area))).resize((16, 16), Image.Resampling.BOX).tobytes()

    with Image.open(HERE.parent / "assets/wallpapers/glacier-arc.png") as source:
        ref = sample(source.convert("RGB"), (source.width - source.height) / 2, 0, source.height)
    actual = sample(Image.frombytes("RGB", (480, 1040), data), x, y, side)
    error = sum(abs(a - b) for a, b in zip(actual, ref)) / len(ref)
    if error > 4.5:
        raise RuntimeError(f"wrong recording artwork in {name}, RGB mean error {error:.2f}")
    print(f"verified {name} artwork, RGB mean error {error:.2f}", flush=True)


def check(qmp, out, root, verifier, *, phone, flac, cover, library, queue, edit_queue=False):
    serial = root / "serial.log"
    wav = root / "guest.wav"
    key, command, desktop_shot, _ = actions(qmp, out, root, verifier, "audio")
    gui["wait_ready"](serial, "software", 240)
    if phone:
        p = mobile["Phone"](qmp, out, root)
        p.frame("home")
        mobile["developer_page"](p, enable=True, prefix="audio-")
    boot = serial.read_text(errors="replace")
    if "audio output = AC97 PCM 48000 Hz stereo" not in boot:
        raise RuntimeError("AC97 not available")
    if phone != ("phone shell ready" in boot):
        raise RuntimeError("use --phone for the phone EFI")

    def wait(n=2):
        gui["wait_for_gui_cycles"](serial, n, timeout=90)

    def shot(name):
        if phone:
            wait()
            return p.frame("audio-" + name)
        return desktop_shot(name)[2]

    def listen(name, *, audible):
        # Measure after the transition and the hardware FIFO drain. The
        # clock is the number of guest updates, independent of TCG speed.
        wait()
        start = wav.stat().st_size
        wait(3 if audible else 2)
        windows = audio_windows(wav, start)
        print(f"{name}: {windows} matching PCM windows", flush=True)
        if audible and windows < 10:
            raise RuntimeError(f"no sustained playback during {name}")
        if not audible and windows != 0:
            raise RuntimeError(f"stale PCM during {name}")

    def open_recording(path):
        key("ctrl", "alt", "t")
        wait()
        command("open video /home/user/" + path)
        wait()
        key("end")
        wait(1)
        key("home")
        wait(1)
        key("l")  # Repeat the short test recording.
        wait(1)

    open_recording("chart.mp3")
    before = shot("paused")
    listen("initial pause", audible=False)
    key("spc")
    running = shot("playing")
    if cover:
        verify_cover(running, "player", 53, 140, 374)
    listen("mp3", audible=True)
    if running == before:
        raise RuntimeError("transport never changed after play")
    key("g")
    album = shot("library")
    if album == running:
        raise RuntimeError("native audio library did not open")
    listen("library in foreground", audible=True)

    if library:
        # The default list sorts by file name. The tagged MP3 is the
        # third entry, following the AAC and M4A copies of the same clip.
        # Keep the body of this exact recording on screen across both
        # taps. This also catches accidental jumps to a full-size player.
        wait(3)
        row = shot("list-playing")
        verify_cover(row, "recording row", 17, 322, 68)
        def switch_row(prior, name):
            p.move(443, 356)
            # A loaded TCG host can deliver motion, press, release and
            # the shell's transport update on four different GUI cycles.
            # Check the actual icon change after a single press.
            wait(1)
            p.button(True)
            p.button(False)
            wait(3)
            p.frame("audio-" + name, lambda frame:
                               mobile["fraction"](prior, frame, (425, 338, 461, 374), 30) >= 0.01)
            wait(1)
            return p.frame("audio-" + name, lambda frame:
                           mobile["fraction"](prior, frame, (425, 338, 461, 374), 30) >= 0.01)

        stopped = switch_row(row, "list-paused")
        verify_cover(stopped, "paused recording row", 17, 322, 68)
        listen("pause from library", audible=False)
        resumed = switch_row(stopped, "list-resumed")
        verify_cover(resumed, "resumed recording row", 17, 322, 68)
        listen("resume from library", audible=True)

    if queue:
        # Return to the current row. Reopening it must retain the repeat
        # state and the very same order as the foreground Photos list.
        p.tap(176, 356)
        wait(4)
        active = shot("queue-start")
        verify_cover(active, "recording from queue", 53, 140, 374)
        key("q")
        menu = shot("queue")
        if mobile["fraction"](active, menu, (198, 562, 448, 945), 25) < 0.08:
            raise RuntimeError("native queue not shown over the player")
        if edit_queue:
            # All seven entries fit the 480x1040 phone. Use the real drag
            # handles, the edit button and the checkbox rather than calling
            # the application API directly. The current MP3 is the third row.
            def drag_handle(y, target):
                p.move(433, y)
                wait(1)
                p.button(True)
                wait(2)
                p.move(433, target)
                wait(2)
                p.button(False)
                wait(3)

            wait(3)
            ready = shot("queue-ready")
            drag_handle(601, 533)
            moved = shot("queue-moved")
            art = (35, 579, 80, 621)
            if mobile["fraction"](ready, moved, art, 26) < 0.45:
                raise RuntimeError("the active artwork did not follow the drag handle")
            drag_handle(533, 601)
            restored = shot("queue-restored")
            if mobile["fraction"](ready, restored, art, 26) > 0.10:
                raise RuntimeError("a return drag did not restore the active artwork")
            p.tap(422, 939)
            wait(3)
            changed = shot("queue-autoplay-off")
            if mobile["fraction"](restored, changed, (393, 924, 447, 954), 26) < 0.18:
                raise RuntimeError("autoplay toggle did not respond")
            p.tap(422, 939)
            wait(3)
            p.tap(389, 400)
            wait(3)
            edit = shot("queue-edit")
            if mobile["fraction"](restored, edit, (34, 454, 55, 475), 26) < 0.25:
                raise RuntimeError("edit did not reveal the remove buttons")
            # Remove the last WAV only from the queue. The sheet adapts to
            # six entries and the active MP3 remains at the same index.
            p.tap(45, 873)
            wait(4)
            shorter = shot("queue-removed")
            if mobile["fraction"](edit, shorter, (37, 370, 449, 415), 26) < 0.22:
                raise RuntimeError("removing a row did not shorten the sheet")
            p.tap(389, 468)
            wait(3)
            key("home")
            key("down")
            key("down")
            print("verified queue drag, autoplay and removal in the native sheet", flush=True)
        # Move from chart.mp3 to chart.opus. Only the MP3 has artwork.
        key("down")
        key("ret")
        wait(5)
        another = shot("queue-next")
        if mobile["fraction"](active, another, (56, 146, 420, 498), 24) < 0.2:
            raise RuntimeError("the next item never replaced the embedded artwork")
        listen("queue Opus", audible=True)
        key("spc")
        wait()
        key("ctrl", "left")
        wait(5)
        restored = shot("queue-paused")
        verify_cover(restored, "queue previous", 53, 140, 374)
        listen("paused queue traversal", audible=False)
        key("spc")
        listen("queue MP3", audible=True)

    if phone:
        p.swipe(236, 1035, 237, 650)
        shot("background")
        listen("home", audible=True)
        p.swipe(428, 18, 418, 730)
        on = shot("controls")
        if cover:
            verify_cover(on, "control center", 371, 159, 64)
        p.tap(298, 187)
        off = shot("controls-paused")
        if mobile["fraction"](on, off, (260, 150, 336, 230), 30) < 0.008:
            raise RuntimeError("play/pause glyph did not change")
        listen("pause from control center", audible=False)
        p.tap(298, 187)
        listen("resume from control center", audible=True)
        key("esc")
        wait()
    else:
        key("alt", "f4")
        wait()

    # A second recording must take ownership even after pausing and
    # closing the new foreground window. The older MP3 stays paused.
    open_recording("spiral.flac" if flac else "chart.opus")
    shot("second")
    listen("second file paused", audible=False)
    key("spc")
    listen("flac" if flac else "ogg opus", audible=True)
    key("alt", "f4")
    shot("closed")
    listen("after close", audible=False)
    log = serial.read_text(errors="replace")
    if "video offloaded to AP worker" not in log or log.count("UEFI entry reached") != 1:
        raise RuntimeError("worker unavailable or guest restarted")
    print("AUDIO_PASS", "phone" if phone else "desktop", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--phone", action="store_true", help="use phone EFI and 480x1040 VirtIO portrait")
    parser.add_argument("--flac", action="store_true", help="use FLAC for the second recording")
    parser.add_argument("--cover", action="store_true", help="verify ID3 artwork in player and mobile controls")
    parser.add_argument("--library", action="store_true", help="tap the mobile audio list and verify playback in place")
    parser.add_argument("--queue", action="store_true", help="open the queue from the audio list and verify MP3, Opus, paused traversal and repeat")
    parser.add_argument("--edit-queue", action="store_true", help="also verify touch reordering, autoplay and removal")
    args = parser.parse_args()
    if args.edit_queue:
        args.queue = True
    if args.queue:
        args.library = True
    if (args.cover or args.library) and not args.phone:
        parser.error("--cover, --library and --queue require --phone")
    run(args, lambda *params: check(*params, phone=args.phone, flac=args.flac,
                                    cover=args.cover, library=args.library, queue=args.queue,
                                    edit_queue=args.edit_queue),
        seed="seed-audio", portrait=args.phone,
        devices=("-audiodev", "wav,id=sink,path=guest.wav,out.frequency=48000,out.channels=2,out.format=s16",
                 "-device", "AC97,audiodev=sink"))
