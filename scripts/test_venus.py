"""The graphics smoke must distinguish guest execution, discovery and fallback."""
from pathlib import Path
import runpy
import unittest

verify = runpy.run_path(str(Path(__file__).with_name("qemu-venus.py")))["verify"]
configure_sdl_environment = runpy.run_path(str(Path(__file__).with_name("qemu-venus.py")))["configure_sdl_environment"]
graphics_qemu_args = runpy.run_path(str(Path(__file__).with_name("gui_fixture.py")))["graphics_qemu_args"]

FRAME = """UEFI entry reached
virgl context ready
pointer = virtio-tablet
gui first frame on GPU"""
VIRGL = FRAME + "\ndisplay compositor=VirGL scanout=virtio-gpu"
VULKAN = FRAME + """\ndisplay compositor=Vulkan/Venus scanout=virtio-gpu
Venus display pipeline ready=true
Venus frames=20 unchanged=3 readback_pixels=1033000 texture_bytes=25000000"""
COMPUTE = """id=4 version=0
venus=Advertised
Venus vkEnumerateInstanceVersion 1.3.309 reply=shm
Venus vkCreateDevice OK api=1.3.305 vendor=0x10005 device=0x0 type=4 queue=0 name=llvmpipe
Venus vkCmdDispatch compose RGBA8 65536/65536 readback=exact
"""


class GraphicsSmoke(unittest.TestCase):
    def test_windows_sdl_does_not_select_linux_offscreen_driver(self):
        import os
        previous = os.environ.get("SDL_VIDEODRIVER")
        os.environ["SDL_VIDEODRIVER"] = "offscreen"
        try:
            configure_sdl_environment(windows=True)
            self.assertNotIn("SDL_VIDEODRIVER", os.environ)
        finally:
            if previous is None:
                os.environ.pop("SDL_VIDEODRIVER", None)
            else:
                os.environ["SDL_VIDEODRIVER"] = previous

    def test_windows_graphics_prefix_avoids_linux_memfd(self):
        windows = graphics_qemu_args("virtio-vga-gl", windows=True)
        self.assertNotIn("memory-backend-memfd", windows)
        self.assertIn("memory-backend-memfd", " ".join(
            graphics_qemu_args("virtio-vga-gl", windows=False)))

    def test_readback_is_required_before_success(self):
        verify(COMPUTE + VULKAN)
        for missing in ("65536/65536", "reply=shm", "gui first frame", "vkCreateDevice OK"):
            with self.assertRaises(RuntimeError):
                verify((COMPUTE + VULKAN).replace(missing, ""))
        for crash in ("PANIC:", "Exception Type", "gpu frame error", "UEFI entry reached"):
            with self.assertRaises(RuntimeError):
                verify(COMPUTE + VULKAN + crash)

    def test_hardware_is_opt_in_and_independent_from_presence(self):
        with self.assertRaises(RuntimeError):
            verify(COMPUTE + VULKAN, physical=True)
        for kind in (1, 2):
            verify(COMPUTE.replace("type=4", f"type={kind}") + VULKAN, physical=True)
        with self.assertRaises(RuntimeError):
            verify(COMPUTE.replace("type=4", "type=3") + VULKAN, physical=True)

    def test_display_cannot_fall_back_or_lose_the_context(self):
        for display in (VIRGL, VULKAN + "Venus frame failed", VULKAN.replace("frames=20", "frames=0")):
            with self.assertRaises(RuntimeError):
                verify(COMPUTE + display)

    def test_reset_requires_ack_then_a_new_frame(self):
        gpu = COMPUTE + VULKAN
        reset = "\ngpu retired reset=true fallback=GOP 1920x1080"
        software = "\ngui first frame (software)"
        verify(gpu + reset + software, reset=True)
        for suffix in ("", software, reset, software + reset, reset.replace("true", "false") + software):
            with self.assertRaises(RuntimeError):
                verify(gpu + suffix, reset=True)
        with self.assertRaises(RuntimeError):
            verify(gpu + reset + software)

    def test_no_venus_fallback(self):
        verify(VIRGL, virgl_only=True)
        with self.assertRaises(RuntimeError):
            verify(VIRGL)
        with self.assertRaises(RuntimeError):
            verify(COMPUTE + VIRGL, virgl_only=True)
