#!/usr/bin/env python3
"""Require a guest Vulkan desktop, or explicitly exercise VirGL fallback."""
import os
import re

from gui_fixture import actions, arguments, gui, run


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
    return [line for line in log.splitlines() if any(k in line for k in ("Venus vk", "gui first frame", "display compositor=", "Venus frames=", "gpu retired"))]


def main():
    parser = arguments(__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--physical", action="store_true", help="require discrete or integrated adapter")
    mode.add_argument("--virgl-only", action="store_true", help="verify fallback without capset 4")
    parser.add_argument("--reset", action="store_true", help="expect a kernel built with gpu-reset-smoke")
    args = parser.parse_args()
    os.environ.setdefault("SDL_VIDEODRIVER", "offscreen")
    os.environ.setdefault("EGL_PLATFORM", "surfaceless")
    graphics = "virtio-vga-gl"
    if not args.virgl_only:
        graphics += ",venus=on,blob=on,hostmem=256M"

    def exercise(qmp, out, root, verifier):
        serial = root / "serial.log"
        gui["wait_ready"](serial, "gpu", 100)
        if args.reset:
            gui["wait_ready"](serial, "software", 60)
        key, command, _, persisted = actions(qmp, out, root, verifier, "graphics")
        key("ctrl", "alt", "t")
        gui["wait_for_gui_cycles"](serial, 2)
        command("echo render > venus.txt")
        if persisted("venus.txt").strip() != b"render":
            raise RuntimeError("terminal did not respond after the graphics test")
        lines = verify(serial.read_text(errors="replace"), virgl_only=args.virgl_only,
                       physical=args.physical, reset=args.reset)
        for line in lines:
            print(line)

    run(args, exercise, graphics=graphics)


if __name__ == "__main__":
    main()
