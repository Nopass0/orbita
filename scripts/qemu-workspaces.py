#!/usr/bin/env python3
"""Exercise four process-backed workspaces on a fresh 1920x1080 guest with a tablet."""
import argparse
from pathlib import Path
import re
import runpy
import secrets
import subprocess
import time

media = runpy.run_path(str(Path(__file__).with_name("qemu-media-ui.py")))
wait_for_gui_cycles = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))["wait_for_gui_cycles"]
Qmp, wait_for = media["Qmp"], media["wait_for"]
read_serial, read_ppm, changed = media["read_serial"], media["read_ppm"], media["changed"]

KEYS = {
    " ": ("spc",), "/": ("slash",), ".": ("dot",), "=": ("equal",),
    "$": ("shift", "4"), "(": ("shift", "9"), ")": ("shift", "0"),
    "&": ("shift", "7"), "|": ("shift", "backslash"),
}


def exercise(qmp, serial, out):
    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.11)

    def type_text(text):
        for c in text:
            keys(*KEYS.get(c, (c,)))

    def move(x, y):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(pos * 32767 / size)}}
            for axis, pos, size in [("x", x, 1920), ("y", y, 1080)]])
        time.sleep(.16)

    def click(x, y):
        move(x, y)
        for down in (True, False):
            qmp.call("input-send-event", events=[
                {"type": "btn", "data": {"button": "left", "down": down}}])
            time.sleep(.16)

    def shot(name):
        # A workspace mount precedes the first scanout. Wait for guest
        # presentation cycles before typing or comparing navigation, even
        # on a busy host. Terminal search checks still use the short pause.
        if name.split("-", 1)[0] in ("editor", "explorer", "preferences") or name == "terminal":
            wait_for_gui_cycles(serial, count=2, timeout=20)
        else:
            time.sleep(.7)
        path = (out / (name + ".ppm")).resolve()
        qmp.call("screendump", filename=str(path))
        width, height, rgb = read_ppm(path)
        assert (width, height) == (1920, 1080)
        # Both the Explorer listing and Settings page occupy this area.
        # Exclude title, sidebar, pointer over the tabs and the taskbar.
        return b"".join(rgb[(y * width + 736) * 3:(y * width + 1310) * 3]
                        for y in range(344, 706))

    def expect_change(before, after, action):
        diff = changed(before, after)
        assert diff > 3000, f"{action}: only {diff} RGB components changed"
        print(action, diff, "changed components", flush=True)

    def expect(offset, pattern, description):
        regex = re.compile(pattern)
        try:
            log = wait_for(serial, 45, lambda s: regex.search(s[offset:]), description)
        except TimeoutError:
            # Shell diagnostics and unsaved-document prompts are on the
            # desktop, while serial only carries process lifecycle events.
            shot("workspace-timeout")
            raise
        match = regex.search(log[offset:])
        print(match.group(), flush=True)
        return match

    identities = {}

    def launch(name, command):
        offset = len(read_serial(serial))
        type_text(command)
        keys("ret")
        match = expect(offset, rf"desktop: workspace {name} pid=(\d+) window=Some\((\d+)\)",
                       f"{name} process and window after {command}")
        pid, window = map(int, match.groups())
        assert pid > 0 and all(pid != p and window != w for p, w in identities.values())
        identities[name] = (pid, window)
        return shot(name)

    def close(name, *, save=False):
        offset = len(read_serial(serial))
        if save:
            # One hardware input batch, with no delay or retries. In a slow
            # guest the close can arrive before the save acknowledgement.
            burst = (("ctrl", True), ("s", True), ("s", False), ("w", True),
                     ("w", False), ("ctrl", False))
            qmp.call("input-send-event", events=[
                {"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": key}}}
                for key, down in burst
            ])
        else:
            keys("ctrl", "w")
        pid, _ = identities[name]
        expect(offset, rf"desktop job {name} exit=0 slices=\d+ pid={pid}\b",
               f"clean exit of {name} pid={pid}")
        time.sleep(.7)

    log = wait_for(serial, 60, lambda s: "gui timings backend=gop" in s, "ready desktop")
    assert "boots=1 " in log, "use a fresh disposable disk"
    assert "pointer = virtio-tablet" in log, "Settings tabs require a virtio tablet"
    move(1480, 852)
    # The shortcut opens the built-in console. Launch the package from it,
    # verify the PID and window, then dismiss just the original console.
    opening = len(log)
    keys("ctrl", "alt", "t")
    builtin = expect(opening, r"desktop: builtin terminal opened window=(\d+)\b",
                     "built-in launch console").group(1)
    launch("terminal", "bg terminal")
    keys("alt", "tab")
    time.sleep(.4)
    keys("alt", "f4")
    expect(opening, rf"desktop: builtin terminal closed window={builtin}\b",
           "dismissed built-in launch console")
    path = "/home/user/ws" + secrets.token_hex(4) + ".txt"
    print("guest test file", path, flush=True)
    type_text(f"write {path} seed")
    keys("ret")
    time.sleep(.5)
    # Overwrite the test file first so silently losing the whole draft
    # cannot pass the editor readback.
    for command in (f"write {path} pending", "pwd", "history 3"):
        type_text(command)
        keys("ret")
        time.sleep(.45)
    # Search the transcript with a partial command in the prompt. There
    # are two copies of "seed", in the prompt and in history 3.
    type_text(f"write {path} se")
    before = shot("terminal-draft")
    keys("ctrl", "f")
    type_text("seed")
    found = shot("terminal-find")
    keys("ret")
    older = shot("terminal-find-older")
    for label, a, b in (("find output", before, found), ("older match", found, older)):
        diff = changed(a, b)
        # A blinking 9x22 prompt cursor alone changes at most 594 components.
        assert diff > 1200, f"terminal {label}: only {diff} RGB components changed"
        print("terminal", label, diff, "changed components", flush=True)
    keys("esc")
    keys("ctrl", "u")
    type_text("pwd")
    keys("ret")
    time.sleep(.45)
    keys("ctrl", "y")
    # Complete "se" to "seed" with the suggestion. The editor readback
    # below will see "sesaved" instead if Right did not accept the suffix.
    keys("right")
    keys("ret")
    time.sleep(.5)
    launch("editor", f"bg editor {path}")
    keys("end")
    type_text("saved")
    # Wait for the acknowledged write, not just for the shortcut to arrive.
    mark = len(read_serial(serial))
    keys("ctrl", "s")
    expect(mark, r"vfs sync wrote [1-9]\d* file\(s\) to disk", "editor write to its disposable disk")
    shot("editor-saved")
    type_text("2")
    close("editor", save=True)

    # This proves the editor read the existing prefix and committed the edit
    # at the requested path. The shell opens Explorer only on an exact match.
    listing = launch("explorer", f"test $(cat {path}) = seedsaved2 && bg explorer /home/user")
    keys("backspace")
    expect_change(listing, shot("explorer-parent"), "Explorer parent folder")
    close("explorer")

    # With only Terminal in the background, Settings starts at (482,228).
    # Its first tab is centred at y=343, the remaining tabs have 38px pitch.
    # The settings process may start only if the previous writes persisted
    # across commands and an out-of-range volume took the failure branch.
    for command in ("prefs previews show", "prefs volume 23", "prefs volume 101 || prefs previews hide"):
        type_text(command)
        keys("ret")
        time.sleep(.5)
    appearance = launch("preferences",
                        "test $(prefs previews) = hide && test $(prefs volume) = 23 && bg preferences appearance")
    click(578, 343 + 2 * 38)
    network = shot("preferences-network")
    expect_change(appearance, network, "Appearance to Network")
    click(578, 343 + 6 * 38)
    about = shot("preferences-about")
    expect_change(network, about, "Network to About")
    close("preferences")
    close("terminal")

    log = read_serial(serial)
    assert log.count("UEFI entry reached") == 1
    assert "exit=139" not in log and "panic" not in log.lower()
    print("workspace launches, saved file readback, navigation and exits passed", identities)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        try:
            exercise(Qmp(proc.stdout, proc.stdin), args.serial, args.output)
        finally:
            proc.terminate()


if __name__ == "__main__":
    main()
