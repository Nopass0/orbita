#!/usr/bin/env python3
"""Boot a trusted x86-64 test-kit directly in Orbita VM on a private Xvfb.

No QEMU, host display, physical devices, guest networking or existing disk.
Run on Linux after building gui_workflow_disk. Use --bundle to test an
extracted distribution including its shell launcher, or specify --efi/--vm.
"""
import argparse
from pathlib import Path
import re
import runpy
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
GUI = runpy.run_path(str(Path(__file__).with_name("vm-window.py")))
WINDOW = (1280, 800)
SAMPLES = ROOT / "crates/orbita-compat/tests/examples"


def launch(args, work):
    if args.bundle is not None:
        # The shell and variable names are part of the Linux distribution.
        # Place the profile under this run's private XDG_DATA_HOME.
        return (["sh", args.bundle.resolve() / "Start-Orbita.sh", "--offline"],
                work / "user data/orbita/test-kit/user.img")
    disk = work / "user.img"
    return ([args.vm.resolve(), "boot", args.efi.resolve(), disk,
             "--window", "--accel=" + args.accel], disk)


def visible(image):
    """Reject the unmapped window, splash, blank wallpaper and missing title."""
    if image.size != (1288, 840):
        return False
    mark = image.crop((8, 7, 30, 29))
    pixels = mark.get_flattened_data() if hasattr(mark, "get_flattened_data") else mark.getdata()
    if sum(blue > red + 60 and blue > 145 and blue > green for red, green, blue in pixels) < 75:
        return False
    from PIL import Image
    body = image.crop((4, 36, 1284, 836)).resize((40, 24), Image.Resampling.BOX)
    return len(body.getcolors(960)) > 100


def verified(log, first=True):
    if "PANIC:" in log or "Orbita OS panic" in log or "test-kit unavailable" in log:
        raise RuntimeError("guest reported a startup failure")
    if "private Ethernet" in log or "UEFI entry reached" in log:
        raise RuntimeError("expected the private offline Orbita VM profile")
    if log.count("Orbita OS: native VM direct entry") != 1:
        return False
    files = re.findall(r"Orbita OS: test-kit ready, new files=(\d+)", log)
    if not GUI["composed"](log, WINDOW):
        return False
    if len(files) != 1 or (int(files[0]) > 0) != first:
        raise RuntimeError("expected test-kit seeding on first launch only, check the chosen EFI")
    return True


def send(keys, *symbols):
    codes = [keys.keycode(keys.display, sym) for sym in symbols]
    for down, seq in [(True, codes), (False, reversed(codes))]:
        for code in seq:
            if not code or not keys.key(keys.display, code, down, 0):
                raise RuntimeError("XTest event failed")
    keys.flush()


def line(keys, text):
    for char in text:
        if char == ">":
            send(keys, 0xffe1, ord("."))
        elif char.isupper():
            send(keys, 0xffe1, ord(char.lower()))
        else:
            send(keys, ord(char))
        time.sleep(0.055)
    send(keys, 0xff0d)


def read(verifier, disk, name):
    result = subprocess.run([verifier, "read", disk, "/home/user/" + name],
                            capture_output=True, timeout=10, check=False)
    if result.returncode == 3:
        return None
    if result.returncode:
        raise RuntimeError("cannot read test volume: " + result.stderr[:256].decode(errors="replace"))
    return result.stdout


def exercise(args, out, keys, env, process, log, disk, first):
    from PIL import Image

    def run(*cmd):
        return subprocess.check_output(cmd, env=env, text=True, timeout=15)

    def wait(name, check):
        return GUI["wait"](process, name, check, args.timeout)

    def locate():
        match = re.search(r'^\s*(0x[0-9a-fA-F]+)\s+"Orbita VM[^"]*"',
                          run("xwininfo", "-root", "-tree"), re.M)
        return match[1] if match else None

    def screenshot(name):
        image = out / (name + ".png")
        run("import", "-silent", "-window", window, "-depth", "8", str(image))
        with Image.open(image) as frame:
            return frame.convert("RGB")

    def transcript():
        return log.read_text(errors="replace")

    window = wait("native window", locate)
    keys.focus(keys.display, int(window, 16), 2, 0)
    keys.flush()
    keys.move(1700, 960)
    x, y, width, height = GUI["geometry"](run("xwininfo", "-id", window))
    if GUI["guest_size"]((width, height), 1) != WINDOW:
        raise RuntimeError("unexpected native client size")
    wait("test-kit and Vulkan", lambda: verified(transcript(), first))
    wait("visible desktop", lambda: visible(screenshot("desktop" if first else "restart")))
    if first:
        send(keys, 0xffe3, 0xffe9, ord("t"))  # Ctrl+Alt+T
        wait("terminal opened", lambda: "desktop: builtin terminal opened" in transcript())
        for file, output, text in (("hello.orbimg", "linux", b"Hello from Linux\n"),
                                   ("hello.exe", "windows", b"Hello from Windows\r\n")):
            line(keys, "compat run /home/user/Lab/Apps/" + file + " > " + output)
            try:
                wait(file + " output", lambda: read(args.verifier, disk, output) == text)
            except Exception:
                screenshot("failed-" + output)
                raise
            print("verified in guest:", file, text, flush=True)
        line(keys, "cat linux windows")
        # A slow renderer may still be painting the command at the next
        # statistics interval. Require both rows of visible text below the
        # prompt. The output itself has already been compared byte by byte.
        def rows_visible():
            image = screenshot("terminal")
            for y in (373, 394):
                row = image.crop((218, y, 418, y + 20)).convert("L")
                if sum(row.histogram()[88:]) < 110:
                    return False
            return True

        wait("terminal output rows", rows_visible)
    keys.move(x + width - 21, y + 18)
    keys.click()
    if process.wait(timeout=args.timeout) or "Orbita VM: guest shutdown" not in transcript():
        raise RuntimeError("native window did not close cleanly")
    if not verified(transcript(), first):
        raise RuntimeError("boot markers changed unexpectedly")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--bundle", type=Path)
    parser.add_argument("--efi", type=Path,
                        default=ROOT / "target/orbita-vm-test/x86_64-orbita-uefi/release/orbita-kernel.efi")
    parser.add_argument("--vm", type=Path, default=ROOT / "target/release/orbita-vm")
    parser.add_argument("--verifier", type=Path, default=ROOT / "target/release/examples/gui_workflow_disk")
    parser.add_argument("--accel", choices=("auto", "software", "kvm"), default="auto")
    parser.add_argument("--timeout", type=float, default=240)
    parser.add_argument("--reboot", action="store_true", help="reopen the private image and check no reseeding")
    args = parser.parse_args()
    if args.bundle and args.accel != "auto":
        parser.error("--bundle validates the unmodified default CPU selection")
    if not args.verifier.is_file():
        parser.error("build gui_workflow_disk first")
    args.verifier = args.verifier.resolve()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="orbita-test-kit-") as directory:
        work = Path(directory).resolve()
        command, disk = launch(args, work)
        with GUI["private_display"](work, out, 1, manager=False) as (keys, env):
            env["XDG_DATA_HOME"] = str(work / "user data")
            for first in ([True, False] if args.reboot else [True]):
                log = out / ("direct.log" if first else "restart.log")
                with log.open("xb") as stream:
                    with subprocess.Popen(command, env=env, cwd=work, stdin=subprocess.DEVNULL,
                                          stdout=stream, stderr=stream) as process:
                        try:
                            exercise(args, out, keys, env, process, log, disk, first)
                        finally:
                            if process.poll() is None:
                                process.kill()
                for path in ("hello.orbimg", "hello.exe", "window.exe", "hello32.exe", "window32.exe",
                             "reader.exe", "reader32.exe"):
                    samples = ROOT / "assets/test-kit" if path == "hello.orbimg" else SAMPLES
                    if read(args.verifier, disk, "Lab/Apps/" + path) != (samples / path).read_bytes():
                        raise RuntimeError(f"missing or different application: {path}")
                if not read(args.verifier, disk, "Рабочий стол/Старт.md"):
                    raise RuntimeError("desktop guide missing")
                for output, expected in (("linux", b"Hello from Linux\n"), ("windows", b"Hello from Windows\r\n")):
                    if read(args.verifier, disk, output) != expected:
                        raise RuntimeError(f"{output} output did not persist")
    print("NATIVE_TEST_KIT_PASS")


if __name__ == "__main__":
    main()
