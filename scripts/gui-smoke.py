#!/usr/bin/env python3
"""Exercise visible Orbita UI on a QEMU VM and optionally capture a terminal frame."""

import argparse
import json
from pathlib import Path
import re
import socket
import subprocess
import time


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
            if "PANIC:" in data or "Exception Type" in data:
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
    """Wait for completed guest frames rather than assuming TCG keeps up with input."""
    marker = "gui stats updates_per_s="
    start = path.read_text(errors="replace").count(marker)
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        log = path.read_text(errors="replace")
        if "PANIC:" in log or "Exception Type" in log:
            raise RuntimeError("guest stopped while processing input")
        if log.count(marker) >= start + count:
            return
        time.sleep(0.25)
    raise TimeoutError("the guest did not finish processing input")


def workspace_flow(args, capture, send, observe):
    """Navigate actual windows via QMP; verify edited text and script on disk."""
    image = args.workspace_disk
    verifier = args.workspace_verifier
    start = capture("workspace-desktop")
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
            "explorer_literal_address_and_escape": True, "editor_saved": True, "editor_cut_paste_crlf": True, "terminal_nested_script": True}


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
    typed("ca")
    key("tab")
    typed("a.t")
    key("tab")
    capture("workspace-terminal-tab")
    typed("> tab.txt")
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

    def verify(marker, status):
        start = time.monotonic()
        while time.monotonic() - start < 30:
            log = args.serial.read_text(errors="replace")
            if "PANIC:" in log or "Exception Type" in log:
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
    return True


def surface_boot_fixture(serial, capture, live, send_key, key_check=None):
    """Check GOP bytes, cleanup and optional modal input from real QMP keys."""
    def wait(marker):
        until = time.monotonic() + 45
        while time.monotonic() < until:
            log = serial.read_text(errors="replace")
            if "PANIC:" in log or "Exception Type" in log:
                raise RuntimeError("guest stopped during the surface fixture")
            if marker in log:
                return log
            time.sleep(0.1)
        raise TimeoutError(marker)

    def exact_pixels(frame):
        w, h, rgb = frame
        assert w >= 160 and h >= 128
        palette = (b"\xdd\x55\x21", b"\x19\xd1\x64",
                   b"\x16\x43\xe4", b"\xf8\x8c\x36")
        equal = 0
        for y in range(64, 128):
            for x in range(64, 160):
                tx, ty = (x - 64) // 8, (y - 64) // 8
                sample = (y * w + x) * 3
                index = (tx // 3 + 2 * (ty // 2)) % 4
                equal += rgb[sample:sample + 3] == palette[index]
        return equal

    log = wait("surface-pilot: fixture tile visible in GOP composition loop")
    if live:
        assert "surface-live-pilot: binary submission accepted; suspended before presentation" in log
        assert "[app] surface-pilot-v1:" not in log
        assert "surface-live-pilot: suspended before presentation" in log
        assert "surface-live-pilot: host observed exit=" not in log
        assert "autorun3 surface-pilot exit=" not in log
    else:
        assert "autorun3 surface-pilot exit=41 ring3" in log
    assert "ring3: cooperative probe state ok=true" in log
    drawn = exact_pixels(capture("surface-pilot-visible"))
    assert drawn == 96 * 64, f"fixture pixels: {drawn}/6144"
    if key_check in ("q", "shortcuts"):
        # None of these may claim the one text slot or reach the desktop.
        for chord in (("ctrl", "t"), ("alt", "f4"), ("ret",)):
            send_key(*chord)
            time.sleep(0.18)
    if key_check == "q":
        send_key("q")
        time.sleep(0.18)  # First key has been released before the second press.
        send_key("w")
    log = wait("surface-pilot: reclaimed and desktop restored")
    if live:
        markers = ["surface-live-pilot: suspended before presentation",
                   "surface-live-pilot: isolated synthetic focus UTF-8 passed",
                   "surface-pilot: fixture tile visible in GOP composition loop",
                   "surface-live-pilot: guest resumed its original main",
                   "surface-live-pilot: host observed exit=Some(41)",
                   "surface-pilot: reclaimed and desktop restored"]
        if key_check == "q":
            markers[3:3] = [
                "surface-live-pilot: additional printable input discarded",
                "surface-live-pilot: input armed only on resume; bad argument rejected",
                "surface-live-pilot: guest consumed key scalar=113",
            ]
        if key_check in ("empty", "shortcuts"):
            markers[3:3] = [
                "surface-live-pilot: input armed only on resume; bad argument rejected",
                "surface-live-pilot: guest had no key",
            ]
            assert "surface-live-pilot: additional printable input discarded" not in log
            assert "surface-live-pilot: guest consumed key scalar=" not in log
        assert all(log.count(marker) == 1 for marker in markers)
        assert [log.index(marker) for marker in markers] == sorted(log.index(marker) for marker in markers)
    remaining = exact_pixels(capture("surface-pilot-reclaimed"))
    assert remaining == 0, f"pixels still match reclaimed fixture: {remaining}"
    return {"present_exact_pixels": drawn, "reclaimed_pixels": remaining}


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
    parser.add_argument("--workspace-terminal-history", action="store_true", help="verify terminal recall and draft restoration")
    parser.add_argument("--workspace-calculator", action="store_true", help="verify calculator input and copied result")
    parser.add_argument("--surface-live-fixture", action="store_true",
                        help="verify pixels before and after the fixture resumes")
    parser.add_argument("--surface-key-check", choices=("q", "empty", "shortcuts"),
                        help="verify the opt-in pinned real-key or empty path")
    parser.add_argument("--surface-boot-fixture", action="store_true",
                        help="verify the opt-in ring-3 package tile and GOP restoration")
    parser.add_argument("--live-app", action="store_true", help="after opening the terminal, run the built-in live calculator")
    args = parser.parse_args()
    if args.surface_key_check and not args.surface_live_fixture:
        parser.error("--surface-key-check requires --surface-live-fixture")
    if args.live_app and not args.capture_terminal:
        parser.error("--live-app requires --capture-terminal")
    if (args.workspace_disk is None) != (args.workspace_verifier is None):
        parser.error("the workspace workflow requires both --workspace-disk and --workspace-verifier")
    if (args.workspace_calculator or args.workspace_terminal_history) and args.workspace_disk is None:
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

        def observe(base, test, label, timeout=20):
            start = time.monotonic()
            while time.monotonic() - start < timeout:
                delta = sample_diff(base, capture(label))
                if test(delta):
                    return delta, time.monotonic() - start
                time.sleep(0.24)
            raise TimeoutError(f"{label}: observed no expected visual transition")

        if args.surface_boot_fixture or args.surface_live_fixture:
            fixture = surface_boot_fixture(args.serial, capture, args.surface_live_fixture,
                                           send, args.surface_key_check)
            (args.output / "surface-fixture-result.json").write_text(json.dumps(fixture, indent=2) + "\n")
            print(json.dumps(fixture))
        time.sleep(1.6)
        if args.workspace_disk is not None:
            result = workspace_flow(args, capture, send, observe)
            if args.workspace_terminal_history:
                result["terminal_history_restored_draft"] = terminal_history_flow(args, capture, send)
                result["terminal_search_recall_cancel"] = terminal_search_flow(args, capture, send)
                result["terminal_clipboard_between_apps_and_tab"] = terminal_clipboard_and_tab_flow(args, capture, send)
            if args.workspace_calculator:
                result["calculator_window_clipboard"] = calculator_window_flow(args, capture, send)
                result["calculator_history_recall"] = result["calculator_window_clipboard"]
            (args.output / "workspace-result.json").write_text(json.dumps(result, indent=2) + "\n")
            print(json.dumps(result))
            return
        baseline = capture("desktop")
        send("meta_l")
        opened, open_s = observe(baseline, lambda d: d >= 0.12, "launcher")
        time.sleep(0.5)
        capture("launcher")
        send("esc")
        closed, close_s = observe(baseline, lambda d: d <= max(0.05, opened * 0.48), "closed")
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
            changed, duration = observe(terminal_base, lambda d: d >= 0.04, "terminal", timeout=30)
            time.sleep(0.5)
            capture("terminal")
            result["terminal_pixel_delta"] = round(changed, 4)
            result["terminal_observed_seconds"] = round(duration, 3)
            if args.live_app:
                live_app_flow(args, capture, send)
                result["live_calculator_ring3"] = True
                result["live_signed_fs_ring3"] = True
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
