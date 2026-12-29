#!/usr/bin/env python3
"""Play the local VP9 + Opus chart in Orbita Browser on an isolated, disposable desktop.

This is a native browser viewer exercise. No HTTP server, guest NIC, page
script, remote content, application-side seek or fake input acknowledgements.
"""
from contextlib import nullcontext
from dataclasses import asdict
import json
from pathlib import Path
import time

from PIL import Image

from gui_fixture import actions, arguments, gui, run, touch
from web_local_player import (DESKTOP, FILE, SOURCE, audio_evidence, identify, locate,
                              references, verify_stages, viewer)
from web_recording import recording


class Playback:
    def __init__(self, qmp, out, root, refs):
        self.qmp = qmp
        self.out = out
        self.root = root
        self.refs = refs
        self.wav = root / "guest.wav"
        self.serial = root / "serial.log"
        self.start = time.monotonic_ns()
        self.stages = {}
        self.pending = "ready"

    def shot(self):
        path = self.root / "offline.ppm"
        self.qmp.call("screendump", filename=str(path))
        width, height, rgb = gui["read_ppm"](path)
        if (width, height) != DESKTOP:
            raise ValueError("unexpected framebuffer")
        return Image.frombytes("RGB", DESKTOP, rgb)

    def wait(self, name, test, *, seconds=18):
        self.pending = name
        limit = time.monotonic() + seconds
        while time.monotonic() < limit:
            image = self.shot()
            stamp = (time.monotonic_ns() - self.start) // 1000
            result = test(image)
            if result:
                box, (frame, err) = result
                self.stages[name] = dict(frame=frame, error_rgb=err, area=asdict(box), capture_us=stamp)
                print(f"LOCAL_PLAYER {name} frame={frame} mean_rgb={err} {box}", flush=True)
                return image, box
            time.sleep(0.045)
        raise TimeoutError(f"missing confirmed frame at {name}")

    def save(self, name, image):
        image.save(self.out / f"{name}.png", compress_level=3)

    def expect(self, name, box, indices, *, absent=None, seconds=18, save=True):
        def test(image):
            match = identify(image, box, self.refs)
            if (match and match[0] in indices
                    and (absent is None or identify(image, absent, self.refs) is None)):
                return box, match
            return None

        image, _ = self.wait(name, test, seconds=seconds)
        if save:
            self.save(name, image)
        return image

    def cycles(self):
        gui["wait_for_gui_cycles"](self.serial, 1)

    def exercise(self, key, command):
        key("ctrl", "l")
        self.cycles()
        command(FILE)
        ready, chart = self.wait("ready", lambda f: locate(f, self.refs, floating=False), seconds=75)
        panel = viewer(ready, chart)
        print(f"LOCAL_PLAYER viewer {panel}", flush=True)
        self.save("ready", ready)
        # Default browser-media order, no captions or quality selector in
        # the local file. Move the real volume slider to about 70%.
        touch(self.qmp, panel.right - 75, panel.bottom - 25)
        self.cycles()
        self.expect("volume", chart, {0})
        self.pending = "audio-start"
        start = max(44, self.wav.stat().st_size)
        touch(self.qmp, *chart.center, quick=True)
        moving = self.expect("motion", chart, range(1, 10), save=False)
        # Stop before encoding the screenshot to avoid a host-side delay.
        touch(self.qmp, *chart.center, quick=True)
        self.save("motion", moving)
        self.cycles()
        first = self.stages["motion"]["frame"]
        self.expect("paused", chart, range(first, 11))
        paused = self.stages["paused"]["frame"]
        time.sleep(0.75)
        self.cycles()
        self.expect("held", chart, {paused})
        hold_ms = (self.stages["held"]["capture_us"] - self.stages["paused"]["capture_us"]) // 1000
        self.pending = "first-audio"
        beginning = audio_evidence(self.wav, start, self.wav.stat().st_size, (5, 7),
                                   self.out / "first.wav")
        # Left edge of the native rail. The decoder must present the
        # initial image again while remaining paused.
        touch(self.qmp, panel.x + 58, panel.bottom - 25)
        self.expect("rewound", chart, {0})
        key("ctrl", "shift", "p")

        def floating(image):
            if identify(image, chart, self.refs) is None:
                return locate(image, self.refs, floating=True)
            return None

        overlay, pip = self.wait("floating", floating)
        self.save("floating", overlay)
        # PiP uses 4px insets, 44px buttons and a 10px track margin at each
        # end. Seek into the middle of frame six, then restore with Escape.
        touch(self.qmp, pip.x + 58 + round((pip.width - 116) * 0.54), pip.bottom - 26)
        self.expect("scrubbed", pip, {6}, absent=chart)
        key("esc")
        self.expect("restored", chart, {6}, absent=pip)
        start = max(44, self.wav.stat().st_size)
        touch(self.qmp, *chart.center, quick=True)
        resumed = self.expect("resumed", chart, range(7, 11), save=False)
        final = self.expect("final", chart, {11}, save=False)
        self.save("resumed", resumed)
        self.save("final", final)
        self.cycles()
        self.pending = "last-audio"
        ending = audio_evidence(self.wav, start, self.wav.stat().st_size, (7, 10), self.out / "last.wav")
        self.pending = "verification"
        verify_stages({k: v["frame"] for k, v in self.stages.items()}, hold_ms)
        log = self.serial.read_text(errors="replace")
        if log.count("UEFI entry reached") != 1 or any(tag in log for tag in gui["GUEST_FAILURES"]):
            raise RuntimeError("guest stopped or restarted")
        return dict(viewer=asdict(panel), pause_ms=hold_ms, audio=dict(first=beginning, last=ending))


def scenario(qmp, out, root, reader, refs, record):
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 120)
    gui["wait_for_gui_cycles"](serial, 1)
    key, command, _, _ = actions(qmp, out, root, reader, "local")
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("open browser")
    gui["wait_for_gui_cycles"](serial, 2)
    capture = recording(qmp, out, gui["read_ppm"], limit_s=180) if record else nullcontext(qmp)
    result = dict(file=FILE, sha256=SOURCE, network=False, codec="VP9 + Opus", verified=False)
    player = None
    try:
        with capture as channel:
            key, command, _, _ = actions(channel, out, root, reader, "local")
            player = Playback(channel, out, root, refs)
            result.update(player.exercise(key, command))
        if record:
            if channel.truncated:
                raise RuntimeError("offline recording hit its duration limit")
            result["recording"] = dict(file="navigation.mp4", fps=4, audio=False)
        result["verified"] = True
    finally:
        if player is not None:
            result["stages"] = player.stages
            if not result["verified"]:
                result["pending"] = player.pending
        (out / "results.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")


def main():
    parser = arguments(__doc__)
    parser.add_argument("--no-record", action="store_true", help="keep the screenshots and PCM only")
    parser.add_argument("--memory-mib", type=int, choices=(768, 1024, 1536, 2048, 3072), default=1024)
    args = parser.parse_args()
    refs = references(Path(__file__).resolve().parents[1])
    devices = ["-audiodev", "wav,id=sink,path=guest.wav,out.frequency=48000,out.channels=2,out.format=s16",
               "-device", "AC97,audiodev=sink"]

    def test(*params):
        scenario(*params, refs, not args.no_record)

    run(args, test, seed="seed-modern-video", network=False, devices=devices, cpus=2,
        memory_mib=args.memory_mib)


if __name__ == "__main__":
    main()
