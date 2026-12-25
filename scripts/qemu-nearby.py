#!/usr/bin/env python3
"""Drive two actual ARM guests through Files, then compare stopped OrbitaFS volumes."""
import argparse
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import time

import orbita_nearby
import orbita_pair

ROOT = Path(__file__).resolve().parents[1]
SIZES = {"a": 95_017, "b": 333_017}


def seed(args):
    args.out.mkdir(mode=0o700, parents=True, exist_ok=False)
    # The new directory belongs only to this test. Never attach or replace
    # a caller's existing volume, even if a previous test was interrupted.
    params = orbita_pair.parse(["init", str(args.out), "--a", "arm64", "--b", "arm64",
                               "--a-image", str(args.image), "--b-image", str(args.image),
                               "--ram", "384", "--cpus", "1", "--disk", "32", "--usb", "on"])
    profile = orbita_pair.profile
    profile.provision(args.out, profile.settings(params))
    for slot in SIZES:
        path = args.out / slot / "disk.img"
        path.rename(path.with_name("blank.img"))
        subprocess.run([args.verifier, f"seed-nearby-{slot}", path], check=True)
    profile.load(args.out)


class Pair:
    def __init__(self, root, process):
        self.root, self.process = root, process

    def call(self, command):
        if self.process.poll() is not None:
            raise RuntimeError(f"VM supervisor stopped. Check {self.root}/pair.log")
        result = orbita_nearby.control(self.root / "run", command, timeout=12)
        if "error" in result:
            raise RuntimeError(f"{command}: {result['error']}")
        return result

    def wait(self, description, check, timeout=30):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if self.process.poll() is not None:
                raise RuntimeError(f"Pair exited while waiting for {description}")
            if check():
                return
            time.sleep(0.14)
        raise TimeoutError(f"{description} in {self.root}, stats={self.call('stats')}")

    def ready(self):
        try:
            info = self.call("status")
        except (FileNotFoundError, ConnectionRefusedError):
            return False
        return all(info[s] and info["guests"][s].get("booted")
                   and info["guests"][s].get("nearby_seen")
                   and not info["guests"][s]["device_errors"] for s in SIZES)

    def gesture(self, slots, x, y, action="tap"):
        for slot in slots:
            self.call(f"qmp {slot} {action} {x} {y}")
        # Touch animations may still be resolving on a software CPU.
        time.sleep(1.6)

    def screen(self, slot, label, check):
        name = self.root / slot / f"{label}.ppm"

        def capture():
            shot = Path(self.call(f"qmp {slot} screenshot")["image"])
            if shot.parent != name.parent:
                raise RuntimeError(f"Unexpected snapshot location {shot}")
            shot.replace(name)
            magic, width, height, maximum, data = name.read_bytes().split(None, 4)
            if (magic, width, height, maximum, len(data)) != (b"P6", b"480", b"1040", b"255", 480 * 1040 * 3):
                raise ValueError(f"Expected a portrait RGB frame in {name}")
            def rgb(x, y):
                i = (480 * y + x) * 3
                return data[i:i + 3]
            return check(rgb)
        self.wait(f"guest {slot}, frame {label}", capture)

    def offer(self, sender, receiver, stage, number):
        self.screen(sender, f"{stage}-file", lambda rgb: rgb(73, 280)[0] > rgb(73, 280)[1] + 40)
        time.sleep(0.55)
        self.gesture(sender, 65, 278, "hold")
        self.screen(sender, f"{stage}-menu", lambda rgb: rgb(120, 307)[2] > 80)
        self.gesture(sender, 164, 400)
        self.screen(sender, f"{stage}-send", lambda rgb: primary(rgb(90, 983)))
        self.gesture(sender, 235, 980)
        self.wait("offer", lambda: self.call("stats")[sender]["offers"] == number)
        self.screen(receiver, f"{stage}-approval",
                    lambda rgb: primary(rgb(315, 978)) and not primary(rgb(90, 983)))
        self.screen(sender, f"{stage}-waiting", lambda rgb: not primary(rgb(90, 983)))
        stats = self.call("stats")[sender]
        if stats["saved"] or stats["bluetooth_bytes"] or stats["usb_bytes"]:
            raise AssertionError(f"Payload sent without consent: {stats}")

    def accept(self, sender, receiver, mode):
        self.gesture(receiver, 340, 980)
        self.wait(f"{mode} acknowledgement", lambda: self.call("stats")[sender]["saved"] == 1)
        stats = self.call("stats")[sender]
        if (stats[f"{mode}_bytes"] != SIZES[sender]
                or stats["bluetooth_bytes"] + stats["usb_bytes"] != SIZES[sender]):
            raise AssertionError(f"Incorrect payload counters: {stats}")
        self.wait("disk mirror", lambda: "ARM64 OrbitaFS batch=1 flushed=true"
                  in (self.root / receiver / "serial.log").read_text(errors="replace"))
        print(f"{sender} -> {receiver} {mode} bytes={SIZES[sender]}", flush=True)
        time.sleep(0.7)


def primary(pixel):
    r, g, b = pixel
    return b > 165 and b > g + 60 and g > r + 20


@contextmanager
def running(root):
    with (root / "pair.log").open("xb") as log:
        proc = subprocess.Popen([sys.executable, "-B", orbita_pair.__file__, "run", root, "--headless"],
                                stdout=log, stderr=subprocess.STDOUT)
        pair = Pair(root, proc)
        try:
            pair.wait("both first frames", pair.ready, 120)
            yield pair
        finally:
            if proc.poll() is None:
                try:
                    pair.call("stop all")
                except (RuntimeError, OSError, ValueError):
                    proc.terminate()
            if proc.wait(timeout=30):
                raise RuntimeError(f"Supervisor failed, see {root}/pair.log")


def exercise(pair):
    # Stock 480x1040 phone, Network shortcut then Nearby in Settings.
    time.sleep(3.0)
    pair.gesture("ab", 405, 600)
    for slot in "ab":
        pair.screen(slot, "network", lambda rgb: max(rgb(210, 630)) < 72 and max(rgb(230, 945)) < 50)
    pair.gesture("ab", 210, 366)
    for slot in "ab":
        pair.screen(slot, "chooser", lambda rgb: 56 < rgb(90, 747)[0] < 115 and 54 < rgb(335, 747)[2] < 120)
    pair.gesture("ab", 239, 750)
    for slot in "ab":
        pair.screen(slot, "bluetooth-linked", lambda rgb: primary(rgb(90, 983)))
    pair.gesture("a", 235, 982)
    pair.offer("a", "b", "bluetooth", 1)
    pair.accept("a", "b", "bluetooth")

    # A is already in Files. Switch through its context sheet and B's
    # network panel. Pull the cable during consent, before the first byte.
    pair.gesture("b", 220, 371)
    pair.gesture("a", 65, 278, "hold")
    pair.screen("a", "switch-menu", lambda rgb: rgb(120, 307)[2] > 80)
    pair.gesture("a", 164, 400)
    pair.gesture("ab", 365, 750)
    for slot in "ab":
        pair.screen(slot, "usb-linked", lambda rgb: primary(rgb(90, 983))
                    and rgb(335, 747)[0] > rgb(215, 746)[0])
    pair.gesture("a", 426, 700)
    pair.gesture("b", 220, 979)
    pair.offer("b", "a", "interrupted", 1)
    pair.call("usb off")
    pair.screen("a", "unplugged", lambda rgb: not primary(rgb(315, 978)))
    pair.call("usb on")
    time.sleep(0.65)
    pair.offer("b", "a", "usb", 2)
    pair.accept("b", "a", "usb")
    pair.gesture("ab", 184, 145)
    for slot in "ab":
        pair.screen(slot, "downloads", lambda rgb: rgb(55, 145)[0] > 165 and rgb(55, 145)[2] < 155)
    return pair.call("stats")


def verify(args):
    def read(slot, path):
        return subprocess.check_output([args.verifier, "read", args.out / slot / "disk.img", "/home/user/" + path])
    result = {}
    for src, dst in (("a", "b"), ("b", "a")):
        name = f"!Orbit-{src.upper()}.bin"
        data = read(src, name)
        if len(data) != SIZES[src] or data != read(dst, "Загрузки/" + name):
            raise AssertionError(f"OrbitaFS content mismatch for {name}")
        result[name] = hashlib.sha256(data).hexdigest()
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="short new private directory")
    parser.add_argument("--image", type=Path, default=ROOT / "target/orbita-phone-arm64.Image")
    parser.add_argument("--verifier", type=Path, default=ROOT / "target/release/examples/gui_workflow_disk")
    args = parser.parse_args()
    args.out = args.out.absolute()
    args.image = args.image.resolve(strict=True)
    args.verifier = args.verifier.resolve(strict=True)
    seed(args)
    with running(args.out) as pair:
        stats = exercise(pair)
    result = {"counters": stats, "sha256": verify(args)}
    (args.out / "proof.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print("ORBITA_PAIR_FILES_PASS", json.dumps(result))


if __name__ == "__main__":
    main()
