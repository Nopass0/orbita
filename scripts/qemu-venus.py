#!/usr/bin/env python3
"""Require a guest Vulkan desktop, or explicitly exercise VirGL fallback."""
import os
import re
import time
import shutil
import subprocess
from contextlib import contextmanager

try:
    from gui_fixture import actions, arguments, gui, run
except ModuleNotFoundError:  # also support `python -m unittest scripts.test_venus`
    import sys
    from pathlib import Path
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from gui_fixture import actions, arguments, gui, run


def configure_sdl_environment(*, windows=None):
    """Select a display driver that exists on the current host.

    SDL's Linux ``offscreen`` driver is not shipped by the Windows QEMU
    builds. Leaving the Windows driver selected lets QEMU create the GL
    context while the verifier still communicates through QMP.
    """
    if windows is None:
        windows = os.name == "nt"
    if windows:
        os.environ.pop("SDL_VIDEODRIVER", None)
    else:
        os.environ.setdefault("SDL_VIDEODRIVER", "offscreen")
    os.environ.setdefault("EGL_PLATFORM", "surfaceless")


def verify(log, *, virgl_only=False, physical=False, reset=False):
    required = ["gui first frame on GPU", "pointer = virtio-tablet", "virgl context ready"]
    if virgl_only:
        required += ["display compositor=VirGL scanout=virtio-gpu"]
    else:
        required += ["display compositor=Vulkan/Venus scanout=virtio-gpu",
                     "Venus display pipeline ready=true"]
        if not re.search(r"Venus frames=[1-9]\d* unchanged=\d+ readback_pixels=[1-9]", log):
            raise RuntimeError("no completed Vulkan frame with pixel readback")
        required += ["id=4 version=0", "venus=Advertised", "Venus vkEnumerateInstanceVersion 1.",
                     "reply=shm", "Venus vkCreateDevice OK api=1.",
                     "Venus vkCmdDispatch compose RGBA8 65536/65536 readback=exact"]
    for marker in required:
        if marker not in log:
            raise RuntimeError(f"missing {marker}")
    warm = log.find("Venus warming up")
    if warm >= 0:
        fallback = log.find("display compositor=VirGL ", warm)
        advanced = log.find("display compositor=Vulkan/Venus ", warm)
        if not (warm < fallback < advanced) or log.count("Venus warming up") != 1:
            raise RuntimeError("invalid cold-start backend transition")
    if virgl_only and ("Venus vk" in log or "venus=Advertised" in log):
        raise RuntimeError("unexpected Venus traffic in VirGL-only configuration")
    if log.count("UEFI entry reached") != 1 or any(
        m in log for m in ("PANIC:", "Exception Type", "gpu frame error", "Venus query unavailable", "Venus frame failed")
    ):
        raise RuntimeError("guest rebooted, crashed or reported a graphics failure")
    retirement = "gpu retired reset=true fallback=GOP"
    software = "gui first frame (software)"
    if reset:
        if not (0 <= log.find("gui first frame on GPU") < log.find(retirement) < log.find(software)):
            raise RuntimeError("expected an acknowledged GPU reset followed by a software frame")
    elif "gpu retired" in log or software in log:
        raise RuntimeError("unexpected switch to software rendering")
    if physical and not re.search(r"Venus vkCreateDevice OK .* type=[12] queue=", log):
        raise RuntimeError("physical Vulkan adapter requested, got a software or virtual device")
    return [line for line in log.splitlines() if any(k in line for k in ("Venus vk", "gui first frame", "display compositor=", "Venus frames=", "Venus warming up", "gpu retired"))]


def wait_for_compositor(serial, virgl_only):
    backend = "VirGL" if virgl_only else "Vulkan/Venus"
    deadline = time.monotonic() + 65
    while time.monotonic() < deadline:
        text = serial.read_text(errors="replace")
        if any(err in text for err in ("PANIC:", "Exception Type", "Venus frame failed", "gpu frame error")):
            raise RuntimeError("guest failed to start the display compositor")
        if f"display compositor={backend} scanout=virtio-gpu" in text:
            return
        time.sleep(0.1)
    raise TimeoutError(f"guest did not start {backend}")


@contextmanager
def gl_display():
    """Isolate SDL from the user's display. QMP can't capture GL-only scanouts."""
    for tool in ("Xvfb", "import", "xwininfo"):
        if not shutil.which(tool):
            raise RuntimeError(f"--launcher requires {tool}")
    with subprocess.Popen(["Xvfb", "-screen", "0", "2048x1280x24", "-displayfd", "1",
                           "-nolisten", "tcp"], stdout=subprocess.PIPE) as server:
        try:
            display = server.stdout.readline().strip().decode("ascii")
            if not display.isdecimal():
                raise RuntimeError("cannot initialize test X server")
            os.environ.update(DISPLAY=f":{display}", SDL_VIDEODRIVER="x11", SDL_VIDEO_WINDOW_POS="0,0")
            os.environ.pop("EGL_PLATFORM", None)
            yield
        finally:
            server.terminate()


def inspect_launcher(qmp, out, serial, key):
    def move(x, y):
        qmp.call("input-send-event", events=[
            dict(type="abs", data=dict(axis=axis, value=round(v * 32767 / limit)))
            for axis, v, limit in (("x", x, 1280), ("y", y, 800))
        ])
        gui["wait_for_gui_cycles"](serial, 1)

    def button(down):
        qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])
        gui["wait_for_gui_cycles"](serial, 1)

    def capture(tag):
        gui["wait_for_gui_cycles"](serial, 2)
        path = out / f"{tag}.ppm"
        windows = subprocess.check_output(["xwininfo", "-root", "-tree"], timeout=5, text=True)
        ids = re.findall(r'^\s*(0x[0-9a-fA-F]+)\s+"QEMU[^"]*"', windows, re.MULTILINE)
        # SDL also has a hidden console for key bindings and the monitor.
        ids = [w for w in ids if "Map State: IsViewable" in
               subprocess.check_output(["xwininfo", "-id", w], timeout=5, text=True,
                                       env={**os.environ, "LC_ALL": "C"})]
        if len(ids) != 1:
            raise RuntimeError(f"expected one SDL scanout, got {windows}")
        subprocess.run(["import", "-silent", "-window", ids[0], "-depth", "8", str(path.resolve())],
                       timeout=12, check=True)
        return gui["read_ppm"](path)

    before = capture("desktop")
    key("meta_l")
    shown = capture("launcher")
    if shown[:2] == (1280, 800):
        move(968, 203)
        button(True)
        move(1008, 203)
        button(False)
        listing = capture("list")
        move(913, 154)
        button(True)
        button(False)
        move(640, 400)
        grid = capture("grid")
        view_diff = gui["sample_diff"](shown, listing)
        grid_diff = gui["sample_diff"](shown, grid)
        print(f"view drag={view_diff:.3f} click back={grid_diff:.3f}", flush=True)
        if view_diff < 0.038 or grid_diff > 0.018:
            raise RuntimeError("expected grid → list → grid")
    key("esc")
    restored = capture("restored")
    changed = gui["sample_diff"](before, shown)
    remaining = gui["sample_diff"](before, restored)
    print(f"launcher {before[0]}x{before[1]} changed={changed:.3f} remaining={remaining:.3f}", flush=True)
    if changed < 0.12 or remaining > 0.015:
        raise RuntimeError("launcher did not open and close cleanly")


def main():
    parser = arguments(__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--physical", action="store_true", help="require discrete or integrated adapter")
    mode.add_argument("--virgl-only", action="store_true", help="verify fallback without capset 4")
    parser.add_argument("--reset", action="store_true", help="expect a kernel built with gpu-reset-smoke")
    parser.add_argument("--cold", action="store_true", help="disable the Mesa shader cache for this guest")
    parser.add_argument("--launcher", action="store_true", help="compare real scanout before and after Super")
    args = parser.parse_args()
    if args.cold:
        os.environ["MESA_SHADER_CACHE_DISABLE"] = "true"
    configure_sdl_environment()
    graphics = "virtio-vga-gl"
    if not args.virgl_only:
        graphics += ",venus=on,blob=on,hostmem=256M"

    def exercise(qmp, out, root, verifier):
        serial = root / "serial.log"
        gui["wait_ready"](serial, "gpu", 100)
        wait_for_compositor(serial, args.virgl_only)
        if args.reset:
            gui["wait_ready"](serial, "software", 60)
        key, command, _, persisted = actions(qmp, out, root, verifier, "graphics")
        if args.launcher:
            inspect_launcher(qmp, out, serial, key)
        key("ctrl", "alt", "t")
        gui["wait_for_gui_cycles"](serial, 2)
        command("echo render > venus.txt")
        if persisted("venus.txt").strip() != b"render":
            raise RuntimeError("terminal did not respond after the graphics test")
        lines = verify(serial.read_text(errors="replace"), virgl_only=args.virgl_only,
                       physical=args.physical, reset=args.reset)
        for line in lines:
            print(line)

    if args.launcher:
        with gl_display():
            run(args, exercise, graphics=graphics)
    else:
        run(args, exercise, graphics=graphics)


if __name__ == "__main__":
    main()
