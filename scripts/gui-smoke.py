#!/usr/bin/env python3
"""Exercise visible Orbita UI on a QEMU VM and optionally capture a terminal frame."""

import argparse
import json
from pathlib import Path
import re
import socket
import subprocess
import time


GUEST_FAILURES = ("PANIC:", "Orbita OS panic", "Exception Type", "Orbita OS: allocation failure")


class Qmp:
    def __init__(self, reader, writer):
        self.reader = reader
        self.writer = writer
        if "QMP" not in self.read():
            raise RuntimeError("QEMU did not send a QMP greeting")
        self.sequence = 0
        self.call("qmp_capabilities")

    def read(self):
        line = self.reader.readline()
        if not line:
            raise RuntimeError("QMP closed the connection")
        return json.loads(line)

    def call(self, name, **args):
        self.sequence += 1
        self.writer.write(json.dumps(
            {"execute": name, "arguments": args, "id": self.sequence}
        ).encode() + b"\n")
        self.writer.flush()
        while True:
            response = self.read()
            if response.get("id") == self.sequence:
                if "error" in response:
                    raise RuntimeError(f"{name}: {response['error']}")
                return response["return"]

def read_ppm(path):
    data = Path(path).read_bytes()
    # Consume only the header separator. A valid first pixel may contain whitespace bytes.
    header = re.match(rb"P6\s+(?:#[^\n]*\n\s*)*(\d+)\s+(\d+)\s+255(?:\r\n|\s)", data)
    if not header:
        raise ValueError(f"invalid PPM header: {path}")
    width, height = map(int, header.groups())
    rgb = data[header.end():]
    if len(rgb) != width * height * 3:
        raise ValueError(f"incomplete PPM image: {path}")
    return width, height, rgb


def sample_diff(before, after):
    width, height, a = before
    if after[:2] != (width, height):
        raise ValueError("display resized during the launcher scenario")
    b = after[2]
    changed = samples = 0
    # Leave the clock/top bar, dock, and the cursor at center out of the comparison.
    for y in range(height // 14, height * 5 // 14, 5):
        for x in range(width * 13 // 40, width * 27 // 40, 5):
            i = (y * width + x) * 3
            changed += sum(abs(a[i + k] - b[i + k]) for k in range(3)) >= 45
            samples += 1
    if not samples:
        raise ValueError("display too small to sample")
    return changed / samples


def wait_ready(path, backend, timeout):
    marker = "gui first frame (software)" if backend == "software" else "gui first frame on GPU"
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if path.exists():
            data = path.read_text(errors="replace")
            if marker in data:
                return
            if any(tag in data for tag in GUEST_FAILURES):
                raise RuntimeError("the guest stopped before producing its first GUI frame")
        time.sleep(0.20)
    raise TimeoutError(f"the guest did not reach {marker!r}")


def disk_sync_count(path):
    """Count guest syncs that wrote at least one file; fail on a guest crash."""
    log = path.read_text(errors="replace")
    if "PANIC:" in log or "Exception Type" in log:
        raise RuntimeError("guest stopped during the desktop workflow")
    return log.count("vfs sync wrote ")


def wait_for_disk_sync(path, previous, timeout=20):
    """Wait for a new persisted write after an action in the graphical guest."""
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        if disk_sync_count(path) > previous:
            return
        time.sleep(0.25)
    raise TimeoutError("guest did not persist a new write")


def wait_for_gui_cycles(path, count=2, timeout=65):
    """Pace input with guest reports. An idle interval can have no displayed frame."""
    marker = "gui stats updates_per_s="
    start = path.read_text(errors="replace").count(marker)
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        log = path.read_text(errors="replace")
        if any(tag in log for tag in GUEST_FAILURES):
            raise RuntimeError("guest stopped while processing input")
        if log.count(marker) >= start + count:
            return
        time.sleep(0.25)
    raise TimeoutError("the guest did not finish processing input")


def desktop_baseline(capture, label, timeout=20):
    """Reject repeated frames of the centred boot logo and a fading desktop."""
    deadline = time.monotonic() + timeout
    previous = None
    while True:
        frame = capture(label)
        width, height, rgb = frame
        # The splash is flat outside its central logo. Sample the upper third,
        # where the desktop has a panel or icons even with a solid wallpaper.
        samples = {
            rgb[i:i + 3]
            for y in range(0, height // 3, max(1, height // 64))
            for i in range(y * width * 3, (y + 1) * width * 3, max(1, width // 64) * 3)
        }
        if len(samples) > 1:
            if previous is not None and sample_diff(previous, frame) <= .005:
                return frame
            previous = frame
        else:
            previous = None
        if time.monotonic() >= deadline:
            raise TimeoutError(f"{label}: the desktop did not appear and settle")
        time.sleep(.24)


def workspace_flow(args, capture, send, observe, click):
    """Navigate actual windows via QMP; verify edited text and script on disk."""
    image = args.workspace_disk
    verifier = args.workspace_verifier
    start = desktop_baseline(capture, "workspace-desktop")
    send("ctrl", "shift", "n")
    observe(start, lambda d: d >= 0.04, "workspace-files", timeout=30)
    wait_for_gui_cycles(args.serial)
    def open_first(label):
        # Selection alone cannot prove that a folder or editor was opened.
        send("down")
        wait_for_gui_cycles(args.serial)
        selected = capture(f"selected-{label}")
        send("ret")
        observe(selected, lambda d: d >= 0.004, f"workspace-{label}", timeout=35)
        wait_for_gui_cycles(args.serial)
        capture(f"workspace-{label}")

    def place_address(value):
        send("ctrl", "l")
        wait_for_gui_cycles(args.serial, count=1)
        key_names = {"/": "slash", ".": "dot", " ": "spc"}
        for char in value:
            send(key_names.get(char, char), hold=170)
            time.sleep(0.64)  # tolerate software-rendered TCG guest input
        wait_for_gui_cycles(args.serial, count=1)
        send("ret")
        wait_for_gui_cycles(args.serial)

    open_first("folder")
    place_address("./nested space")
    capture("workspace-nested")
    place_address("./missing")
    capture("workspace-invalid-address")
    send("esc")
    wait_for_gui_cycles(args.serial, count=1)
    open_first("editor")
    before = disk_sync_count(args.serial)
    if args.workspace_keyboard_layout:
        assert start[:2] == (1920, 1080), "layout click coordinates require 1920×1080"
        assert "pointer = virtio-tablet" in args.serial.read_text(errors="replace")
        send("alt", "shift")
        wait_for_gui_cycles(args.serial)
        click(1692, 20)  # Open the layout menu without changing the layout or editor focus.
        wait_for_gui_cycles(args.serial)
        capture("workspace-keyboard-layout-menu")
        send("esc")
        wait_for_gui_cycles(args.serial)
        send("f")  # ЙЦУКЕН physical F -> Cyrillic а; Escape did not change RU.
        wait_for_gui_cycles(args.serial)
        capture("workspace-keyboard-layout-ru")
        click(1692, 20)
        wait_for_gui_cycles(args.serial)
        send("up")  # Keyboard: from checked Russian to English.
        wait_for_gui_cycles(args.serial)
        send("ret", hold=800)  # Selection must not insert a newline in the editor.
        wait_for_gui_cycles(args.serial)
        send("x")
        wait_for_gui_cycles(args.serial)
        capture("workspace-keyboard-layout-en")
        click(1692, 20)
        wait_for_gui_cycles(args.serial)
        click(1750, 104)  # Mouse: back to Russian using the second row.
        wait_for_gui_cycles(args.serial)
        send("f")
        wait_for_gui_cycles(args.serial)
        send("ctrl", "s")
        wait_for_disk_sync(args.serial, before)
        subprocess.run([verifier, "verify-keyboard-menu", image], check=True)
        send("alt", "shift")  # Restore EN for the unchanged workspace scenario.
        wait_for_gui_cycles(args.serial)
        before = disk_sync_count(args.serial)
        send("home")
        wait_for_gui_cycles(args.serial)
        send("delete")
        wait_for_gui_cycles(args.serial)
        send("right")
        wait_for_gui_cycles(args.serial)
        send("delete")
        wait_for_gui_cycles(args.serial)
    else:
        send("x")
        wait_for_gui_cycles(args.serial)
    # A real multiline cut/paste must round-trip the old text. Inserting
    # "z" before pasting makes an ignored cut or paste distinguishable.
    send("ctrl", "a")
    time.sleep(0.30)
    send("ctrl", "x")
    wait_for_gui_cycles(args.serial)
    send("z")
    wait_for_gui_cycles(args.serial)
    send("ctrl", "v")
    wait_for_gui_cycles(args.serial)
    send("ctrl", "s")
    try:
        wait_for_disk_sync(args.serial, before)
    finally:
        capture("workspace-saved")
    subprocess.run([verifier, "verify-editor", image], check=True)
    if args.workspace_editor:
        # Change one match in a second field, save and read exact disk bytes.
        # After cycling tabs the first document must still own its undo log.
        def editor_keys(*chords):
            for chord in chords:
                send(*chord.split("+"))
                wait_for_gui_cycles(args.serial, count=1)

        editor_keys("ctrl+h", *"workflow", "tab", *"notes")
        capture("workspace-replace")
        editor_keys("ret", "esc")
        before = disk_sync_count(args.serial)
        send("ctrl", "s")
        wait_for_disk_sync(args.serial, before)
        subprocess.run([verifier, "verify-replacement", image], check=True)
        editor_keys("ctrl+t", "ctrl+tab", "ctrl+z", "alt+z", "ctrl+equal")
        capture("workspace-editor-tabs")
        before = disk_sync_count(args.serial)
        send("ctrl", "s")
        wait_for_disk_sync(args.serial, before)
        subprocess.run([verifier, "verify-editor", image], check=True)
    editor = capture("workspace-saved")
    send("ctrl", "alt", "t")
    observe(editor, lambda d: d >= 0.025, "workspace-terminal", timeout=30)
    wait_for_gui_cycles(args.serial)
    before = disk_sync_count(args.serial)
    for key in ("s", "h", "spc", "r", "u", "n", "dot", "s", "h"):
        send(key)
        time.sleep(0.24)
    wait_for_gui_cycles(args.serial)
    send("ret")
    try:
        wait_for_disk_sync(args.serial, before)
    except TimeoutError:
        # Read-only and gives a specific error if no proof file exists.
        subprocess.run([verifier, "verify", image], check=True)
        raise
    finally:
        capture("workspace-script")
    subprocess.run([verifier, "verify", image], check=True)
    return {"backend": args.backend, "resolution": list(start[:2]),
            "explorer_literal_address_and_escape": True, "editor_saved": True, "editor_cut_paste_crlf": True, "terminal_nested_script": True,
            **({"editor_find_replace_undo_tabs": True} if args.workspace_editor else {}),
            **({"keyboard_layout_shortcut_and_tray": True, "keyboard_layout_menu": True} if args.workspace_keyboard_layout else {})}


def type_console_text(value, send, after_key=None):
    """Type ASCII with real key events; optional after_key fences each key in the guest."""
    special = {
        " ": ("spc",), "-": ("minus",), "(": ("shift", "9"), ")": ("shift", "0"),
        "*": ("shift", "8"), "+": ("shift", "equal"), ":": ("shift", "semicolon"),
        ">": ("shift", "dot"), "/": ("slash",), ".": ("dot",), ",": ("comma",),
    }
    for ch in value:
        send(*special.get(ch, (ch,)), hold=155)
        time.sleep(0.25)  # Let the synthetic key release before waiting on the guest.
        if after_key is not None:
            after_key()


def wait_for_appearance_redraw(path, offset, resolution, timeout=65):
    """Require a newly attached Language pane and, on async GOP, a large repaint."""
    width, height = resolution
    deadline = time.monotonic() + timeout
    opened = None
    peak = 0
    while time.monotonic() < deadline:
        log = path.read_bytes()
        tail = log[offset:].decode(errors="replace")
        if any(tag in tail for tag in GUEST_FAILURES):
            raise RuntimeError("guest stopped while opening Settings")
        opened = re.search(r"desktop: builtin settings opened section=(\S+) window=(\d+)\r?\n",
                           tail)
        if opened:
            if opened[1] != "language" or not int(opened[2]):
                raise AssertionError(f"appearance: unexpected Settings window: {opened[0]!r}")
            if b"gui first frame (software) async AP" not in log[:offset]:
                return  # Synchronous renderers have no AP raster reports.
            # A stats interval can have no scanout, or only a caret/scrollbar.
            # The GOP worker reports pixels_max after copying an actual frame.
            peak = max((int(n) for n in re.findall(
                r"gui raster frames=[1-9]\d* [^\n]*?\bpixels_max=(\d+)\s",
                tail[opened.end():])), default=0)
            if peak >= width * height * .02:
                return
        time.sleep(.25)
    if not opened:
        raise TimeoutError("appearance: no new built-in Settings window after Enter")
    raise TimeoutError(f"appearance: Language opened without a large repaint (pixels_max={peak})")


def settled_appearance(serial, terminal, capture, timeout=40):
    """Keep the first transition separate from a legible, stationary panel."""
    end = time.monotonic() + timeout
    previous = None
    while (remaining := end - time.monotonic()) > 0:
        # Sampling two identical scanouts in quick succession can capture a
        # single stalled fade frame under TCG. Require distinct guest reports.
        wait_for_gui_cycles(serial, count=1, timeout=remaining)
        shot = capture("appearance-settings-en")
        delta = sample_diff(terminal, shot)
        if delta < .08:
            previous = None
            continue
        if previous is not None and sample_diff(previous, shot) <= .005:
            return delta
        previous = shot
    raise TimeoutError("appearance: Settings did not settle on a visible panel")


def appearance_flow(args, capture, send, observe):
    """Read changed preferences from a normal native app, then show the new settings pane."""
    def wait_line(text, *, after=None):
        deadline = time.monotonic() + 35
        while time.monotonic() < deadline:
            log = args.serial.read_text(errors="replace")
            if any(tag in log for tag in GUEST_FAILURES):
                raise RuntimeError(f"guest stopped while waiting for {text}")
            if after is not None:
                log = log.partition(after)[2]
            if text in log:
                return
            time.sleep(.3)
        raise TimeoutError(f"appearance: missing {text}")

    def command(line, label, fence_each_key=False):
        # Large theme redraws in software QEMU can delay input polling.
        # Fence the native launch command at the guest rather than assuming
        # the host has delivered every short press in a single frame.
        if fence_each_key:
            type_console_text(line, send, after_key=lambda: wait_for_gui_cycles(args.serial, count=1))
        else:
            for char in line:
                send("spc" if char == " " else char, hold=155)
                time.sleep(.57)
        wait_for_gui_cycles(args.serial, count=1)
        capture(f"appearance-input-{label}")
        offset = args.serial.stat().st_size
        entered = time.monotonic()
        send("ret")
        wait_for_gui_cycles(args.serial, count=1)
        capture(f"appearance-command-{label}")
        return offset, entered

    wait_line("desktop: builtin terminal opened window=")
    wait_line("[app] appearance SDK: theme=dark lang=ru revision=0")
    command("theme light", "theme")
    wait_line("appearance theme=light lang=ru revision=1")
    command("lang en", "language")
    wait_line("appearance theme=light lang=en revision=2")
    command("pkg install sysinfo", "install")
    command("run sysinfo", "native", fence_each_key=True)
    current = "[app] appearance SDK: theme=light lang=en revision=2"
    wait_line(current)
    # This first print precedes the app-local preference checks and I/O.
    # An autorun instance on this same boot already printed the override line.
    wait_line("[app] appearance SDK override: independent, inherited and reset correctly",
              after=current)
    wait_line("Orbita OS: app sysinfo exited with code 0", after=current)
    wait_line("Orbita OS: appearance saved")
    wait_for_gui_cycles(args.serial, count=1)
    terminal = capture("appearance-terminal")
    offset, entered = command("open settings language", "settings", fence_each_key=True)
    try:
        wait_for_appearance_redraw(args.serial, offset, terminal[:2])
    except (AssertionError, TimeoutError):
        capture("appearance-settings-en")
        raise
    delta, _ = observe(terminal, lambda d: d >= .02, "appearance-opening-en", timeout=30)
    print(f"Appearance settings visual transition {delta:.4f} after {time.monotonic() - entered:.3f}s from Enter")
    final = settled_appearance(args.serial, terminal, capture)
    print(f"Appearance settings settled {final:.4f} after {time.monotonic() - entered:.3f}s from Enter")
    return True


def terminal_history_flow(args, capture, send):
    """Prove which command Up selected and which draft Down restored, on disk."""
    before = disk_sync_count(args.serial)
    type_console_text("echo draft > draft.txt", send)
    wait_for_gui_cycles(args.serial, count=1)
    send("up")
    wait_for_gui_cycles(args.serial, count=1)
    send("ctrl", "a")
    wait_for_gui_cycles(args.serial, count=1)
    send("ctrl", "c")
    wait_for_gui_cycles(args.serial, count=1)
    send("down")
    wait_for_gui_cycles(args.serial, count=1)
    send("ret")
    wait_for_disk_sync(args.serial, before)
    before = disk_sync_count(args.serial)
    type_console_text("echo ", send)
    send("ctrl", "v")
    wait_for_gui_cycles(args.serial, count=1)
    type_console_text(" > recall.txt", send)
    wait_for_gui_cycles(args.serial, count=1)
    send("ret")
    try:
        wait_for_disk_sync(args.serial, before)
    finally:
        capture("workspace-terminal-history")
    subprocess.run([args.workspace_verifier, "verify-terminal-history", args.workspace_disk], check=True)
    return True


def terminal_search_flow(args, capture, send):
    """Recall an older match only for editing; escape restores a second draft."""
    def key(*names):
        send(*names)
        wait_for_gui_cycles(args.serial, count=1)

    before = disk_sync_count(args.serial)
    key("ctrl", "r")
    type_console_text("run.sh", send)
    wait_for_gui_cycles(args.serial, count=1)
    key("ctrl", "r")  # skip the newer echo command with the same substring
    capture("workspace-terminal-search")
    key("ret")  # recall only; sh run.sh must not run
    if disk_sync_count(args.serial) != before:
        raise AssertionError("history search ran the command instead of editing")
    key("ctrl", "a")
    key("ctrl", "c")
    key("end")
    key("ctrl", "c")  # clear the prompt; keep clipboard
    type_console_text("echo ", send)
    key("ctrl", "v")
    type_console_text(" > search.txt", send)
    key("ret")
    wait_for_disk_sync(args.serial, before)
    before = disk_sync_count(args.serial)
    type_console_text("echo kept > escape.txt", send)
    key("ctrl", "r")
    type_console_text("nomatch", send)
    key("esc")
    key("ret")
    wait_for_disk_sync(args.serial, before)
    subprocess.run([args.workspace_verifier, "verify-terminal-search", args.workspace_disk], check=True)
    return True


def terminal_clipboard_and_tab_flow(args, capture, send):
    """Exercise keyboard selection, clipboard in two apps, keypad Enter and Tab."""
    def key(*names):
        send(*names)
        wait_for_gui_cycles(args.serial, count=1)

    def typed(value):
        type_console_text(value, send)
        wait_for_gui_cycles(args.serial, count=1)

    typed("echo payload")
    key("shift", "home")
    key("ctrl", "shift", "c")
    key("end")
    key("ctrl", "c")
    typed("edit clip.txt")
    key("ret")
    key("ctrl", "v")
    before = disk_sync_count(args.serial)
    key("ctrl", "s")
    wait_for_disk_sync(args.serial, before)
    key("ctrl", "alt", "t")
    key("ctrl", "shift", "v")
    typed(" > clip-run.txt")
    before = disk_sync_count(args.serial)
    key("kp_enter")
    wait_for_disk_sync(args.serial, before)
    # "ca" is ambiguous (cat, call). Complete the separator after the
    # full command, then exercise filename completion in the real shell.
    typed("cat")
    key("tab")
    typed("a.t")
    key("tab")
    capture("workspace-terminal-tab")
    typed("> tab.txt")
    before = disk_sync_count(args.serial)
    key("ret")
    wait_for_disk_sync(args.serial, before)
    # Switch sessions with a pending, unsubmitted line. Find text in
    # the second session via the UI and prove the clipboard on disk.
    typed("echo pending")
    key("ctrl", "t")
    typed("echo fromsecond")
    key("ret")
    typed("echo ")
    key("ctrl", "shift", "f")
    typed("fromsec")
    capture("workspace-output-search")
    key("ctrl", "shift", "c")
    key("esc")
    key("ctrl", "v")
    typed(" > hit.txt")
    before = disk_sync_count(args.serial)
    key("ret")
    wait_for_disk_sync(args.serial, before)
    key("ctrl", "w")
    typed(" > draft.txt")
    before = disk_sync_count(args.serial)
    key("ret")
    wait_for_disk_sync(args.serial, before)
    subprocess.run([args.workspace_verifier, "verify-terminal-input", args.workspace_disk], check=True)
    return True


def calculator_window_flow(args, capture, send):
    """Recall a mixed-separator decimal result and verify the exact copied bytes."""
    def type_text(value):
        type_console_text(value, send)

    type_text("open calculator")
    wait_for_gui_cycles(args.serial, count=1)
    send("ret")
    wait_for_gui_cycles(args.serial)
    type_text("-(3+4)*2+0,123456789012345678901234+.2")
    wait_for_gui_cycles(args.serial, count=1)
    send("ret")
    wait_for_gui_cycles(args.serial)
    capture("workspace-calculator")
    send("esc")
    wait_for_gui_cycles(args.serial, count=1)
    type_text("8+1")
    wait_for_gui_cycles(args.serial, count=1)
    send("ret")
    wait_for_gui_cycles(args.serial, count=1)
    send("esc")
    wait_for_gui_cycles(args.serial, count=1)
    send("up")
    wait_for_gui_cycles(args.serial, count=1)
    send("up")
    wait_for_gui_cycles(args.serial)
    capture("workspace-calculator-history")
    send("ctrl", "c")
    wait_for_gui_cycles(args.serial, count=1)
    send("ctrl", "w")
    wait_for_gui_cycles(args.serial)
    before = disk_sync_count(args.serial)
    # The first input after returning to the terminal can overlap a slow
    # redraw in TCG. Let the guest consume each key release and make paste a
    # separate input step; the disk verifier still requires every byte.
    type_console_text("echo calc:", send,
                      after_key=lambda: wait_for_gui_cycles(args.serial, count=1))
    send("ctrl", "v")
    wait_for_gui_cycles(args.serial, count=1)
    type_text(" > /home/user/calc-proof.txt")
    wait_for_gui_cycles(args.serial, count=1)
    send("ret")
    try:
        wait_for_disk_sync(args.serial, before)
    finally:
        capture("workspace-calculator-proof")
    subprocess.run([args.workspace_verifier, "verify-calculator", args.workspace_disk], check=True)
    return True


def live_app_flow(args, capture, send):
    """Run the calculator and signed filesystem fixture in the live terminal."""
    def command(line):
        wait_for_gui_cycles(args.serial)
        for ch in line:
            send("spc" if ch == " " else ch)
            time.sleep(0.18)
        wait_for_gui_cycles(args.serial)
        send("ret")

    def verify(marker, status, after=0):
        start = time.monotonic()
        while time.monotonic() - start < 30:
            log = args.serial.read_bytes()[after:].decode(errors="replace")
            if ("PANIC:" in log or "Orbita OS panic" in log or
                    "Exception Type" in log):
                raise RuntimeError("guest stopped during the live native application test")
            if marker in log and status in log:
                return
            time.sleep(0.25)
        raise TimeoutError(f"live application did not log {marker!r}")

    command("run calculator")
    verify("[app] calculator smoke:", "app calculator exited with code 0")
    wait_for_gui_cycles(args.serial)
    capture("live-calculator")
    command("run hello")
    verify("[app] signed filesystem count smoke passed", "app hello exited with code 0")
    wait_for_gui_cycles(args.serial)
    capture("live-native-files")

    if args.live_package_lifecycle:
        command("pkg remove calculator")
        wait_for_gui_cycles(args.serial)
        capture("live-package-removed")
        before = args.serial.stat().st_size
        command("run calculator")
        wait_for_gui_cycles(args.serial, count=2)
        removed = args.serial.read_bytes()[before:].decode(errors="replace")
        assert "app calculator exited with code 0" not in removed
        capture("live-package-absent")

        command("pkg install calculator")
        wait_for_gui_cycles(args.serial)
        capture("live-package-volatile")
        before = args.serial.stat().st_size
        command("run calculator")
        verify("[app] calculator smoke:", "app calculator exited with code 0", before)
        wait_for_gui_cycles(args.serial)
        capture("live-package-restored")
    return True



def terminal_package_flow(args, capture, send):
    """Launch the actual packaged native text model from the guest shell."""
    def command(line, label):
        def ready():
            wait_for_gui_cycles(args.serial, count=1)

        ready()
        type_console_text(line, send, after_key=ready)
        capture(f"native-terminal-{label}-typed")
        send("ret")

    name = "terminal-session-probe"
    marker = "[app] terminal session probe: split UTF-8, bounded scrollback and CR updates verified"
    before = len(args.serial.read_bytes())
    command(f"pkg install {name}", "install")
    wait_for_gui_cycles(args.serial, count=2)
    capture("native-terminal-installed")
    command(f"run {name}", "launch")
    deadline = time.monotonic() + 35
    while time.monotonic() < deadline:
        view = args.serial.read_bytes()[before:].decode(errors="replace")
        if "PANIC:" in view or "Exception Type" in view:
            raise RuntimeError("guest failed while launching the native terminal probe")
        if marker in view and f"app {name} exited with code 0" in view:
            capture("native-terminal-session-probe")
            return True
        time.sleep(.25)
    capture("native-terminal-failure")
    raise TimeoutError("native terminal package did not emit the exact success marker")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    transport = parser.add_mutually_exclusive_group(required=True)
    transport.add_argument("--qmp", type=Path, help="local QMP Unix socket")
    transport.add_argument("--qemu", nargs=argparse.REMAINDER,
                           help="QEMU executable and arguments; adds -qmp stdio")
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--backend", choices=("software", "virgl"), default="software")
    parser.add_argument("--timeout", type=float, default=90.0)
    parser.add_argument("--capture-terminal", action="store_true",
                        help="open the terminal with Ctrl+Alt+T and capture it")
    parser.add_argument("--workspace-disk", type=Path, help="run the nested folder workflow against this seeded disk")
    parser.add_argument("--workspace-verifier", type=Path, help="path to gui_workflow_disk executable")
    parser.add_argument("--workspace-keyboard-layout", action="store_true",
                        help="verify a layout shortcut and mouse switch before the nested workflow")
    parser.add_argument("--workspace-terminal-history", action="store_true", help="verify terminal recall and draft restoration")
    parser.add_argument("--workspace-editor", action="store_true", help="verify replace, tab navigation and undo on disk")
    parser.add_argument("--workspace-calculator", action="store_true", help="verify calculator input and copied result")
    parser.add_argument("--appearance-session", action="store_true", help="verify session theme/language and read them from an app")
    parser.add_argument("--live-app", action="store_true", help="after opening the terminal, run the built-in live calculator")
    parser.add_argument("--live-package-lifecycle", action="store_true",
                        help="also remove, verify absence and reinstall the calculator in RAM")
    parser.add_argument("--terminal-package", action="store_true", help="install and run the native terminal text probe")
    args = parser.parse_args()
    if args.live_package_lifecycle and not args.live_app:
        parser.error("--live-package-lifecycle requires --live-app")
    if (args.terminal_package or args.live_app or args.appearance_session) and not args.capture_terminal:
        parser.error("terminal, live app and appearance checks require --capture-terminal")
    if (args.workspace_disk is None) != (args.workspace_verifier is None):
        parser.error("the workspace workflow requires both --workspace-disk and --workspace-verifier")
    if (args.workspace_editor or args.workspace_calculator or args.workspace_terminal_history or args.workspace_keyboard_layout) and args.workspace_disk is None:
        parser.error("workspace extensions require the workspace disk and verifier")
    args.output.mkdir(parents=True, exist_ok=True)
    process = connection = stream = None
    try:
        if args.qemu is not None:
            if not args.qemu:
                parser.error("--qemu requires an executable and its arguments")
            process = subprocess.Popen(
                [*args.qemu, "-qmp", "stdio"],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            )
            qmp = Qmp(process.stdout, process.stdin)
        else:
            connection = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            connection.settimeout(15)
            connection.connect(str(args.qmp))
            stream = connection.makefile("rwb")
            qmp = Qmp(stream, stream)
        wait_ready(args.serial, args.backend, args.timeout)
        def capture(name):
            path = (args.output / f"{name}.ppm").resolve()
            qmp.call("screendump", filename=str(path))
            return read_ppm(path)

        def send(*names, hold=110):
            qmp.call("send-key", keys=[{"type": "qcode", "data": name} for name in names],
                     **{"hold-time": hold})

        def click(x, y):
            qmp.call("input-send-event", events=[
                {"type": "abs", "data": {"axis": axis, "value": round(v * 32767 / length)}}
                for axis, v, length in (("x", x, 1920), ("y", y, 1080))])
            wait_for_gui_cycles(args.serial)
            for down in (True, False):
                qmp.call("input-send-event", events=[
                    {"type": "btn", "data": {"down": down, "button": "left"}}])
                wait_for_gui_cycles(args.serial)

        def observe(base, test, label, timeout=20):
            start = time.monotonic()
            while time.monotonic() - start < timeout:
                delta = sample_diff(base, capture(label))
                if test(delta):
                    return delta, time.monotonic() - start
                time.sleep(0.24)
            raise TimeoutError(f"{label}: observed no expected visual transition")

        # The first frame can be the boot logo. Wait for the guest to finish
        # a reporting interval before sending shortcuts, including under TCG.
        wait_for_gui_cycles(args.serial, count=1)
        if args.workspace_disk is not None:
            result = workspace_flow(args, capture, send, observe, click)
            if args.workspace_terminal_history:
                result["terminal_history_restored_draft"] = terminal_history_flow(args, capture, send)
                result["terminal_search_recall_cancel"] = terminal_search_flow(args, capture, send)
                result["terminal_clipboard_between_apps_and_tab"] = terminal_clipboard_and_tab_flow(args, capture, send)
                result["terminal_output_search_tabs_draft"] = True
            if args.workspace_calculator:
                result["calculator_window_clipboard"] = calculator_window_flow(args, capture, send)
                result["calculator_history_recall"] = result["calculator_window_clipboard"]
            (args.output / "workspace-result.json").write_text(json.dumps(result, indent=2) + "\n")
            print(json.dumps(result))
            return
        # Under TCG, an already queued launcher animation can keep GOP busy
        # for several reporting intervals before it starts drawing the close.
        startup_timeout = 65 if args.appearance_session else 20
        baseline = desktop_baseline(capture, "desktop", timeout=startup_timeout)
        send("meta_l")
        opened, open_s = observe(baseline, lambda d: d >= 0.12, "launcher", timeout=startup_timeout)
        time.sleep(0.5)
        capture("launcher")
        send("esc")
        closed, close_s = observe(baseline, lambda d: d <= max(0.05, opened * 0.48), "closed",
                                  timeout=startup_timeout)
        result = {
            "backend": args.backend,
            "resolution": list(baseline[:2]),
            "opened_pixel_delta": round(opened, 4),
            "closed_pixel_delta": round(closed, 4),
            "open_observed_seconds": round(open_s, 3),
            "close_observed_seconds": round(close_s, 3),
        }
        if args.capture_terminal:
            # Let the close animation settle before using the desktop as the
            # base for a second, independent keyboard-driven transition.
            time.sleep(0.5)
            terminal_base = capture("desktop")
            send("ctrl", "alt", "t")
            changed, duration = observe(terminal_base, lambda d: d >= 0.04, "terminal",
                                        timeout=max(30, startup_timeout))
            time.sleep(0.5)
            capture("terminal")
            result["terminal_pixel_delta"] = round(changed, 4)
            result["terminal_observed_seconds"] = round(duration, 3)
            if args.appearance_session:
                result["appearance_session"] = appearance_flow(args, capture, send, observe)
            if args.live_app:
                live_app_flow(args, capture, send)
                result["live_calculator_ring3"] = True
                result["live_signed_fs_ring3"] = True
            if args.terminal_package:
                result["native_terminal_package"] = terminal_package_flow(args, capture, send)
        (args.output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps(result))
    finally:
        if process is not None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        if stream is not None:
            stream.close()
        if connection is not None:
            connection.close()


if __name__ == "__main__":
    main()
