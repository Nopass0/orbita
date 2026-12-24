"""The graphics smoke must distinguish guest execution, discovery and fallback."""
from pathlib import Path
import runpy
import unittest

verify = runpy.run_path(str(Path(__file__).with_name("qemu-venus.py")))["verify"]

VIRGL = """UEFI entry reached
virgl context ready
pointer = virtio-tablet
gui first frame on GPU"""
COMPUTE = """id=4 version=0
venus=Advertised
Venus vkEnumerateInstanceVersion 1.3.309 reply=shm
Venus vkCreateDevice OK api=1.3.305 vendor=0x10005 device=0x0 type=4 queue=0 name=llvmpipe
Venus vkCmdDispatch compose RGBA8 65536/65536 readback=exact
"""


class GraphicsSmoke(unittest.TestCase):
    def test_readback_is_required_before_success(self):
        verify(COMPUTE + VIRGL)
        for missing in ("65536/65536", "reply=shm", "gui first frame", "vkCreateDevice OK"):
            with self.assertRaises(RuntimeError):
                verify((COMPUTE + VIRGL).replace(missing, ""))
        for crash in ("PANIC:", "Exception Type", "gpu frame error", "UEFI entry reached"):
            with self.assertRaises(RuntimeError):
                verify(COMPUTE + VIRGL + crash)

    def test_hardware_is_opt_in_and_independent_from_presence(self):
        with self.assertRaises(RuntimeError):
            verify(COMPUTE + VIRGL, physical=True)
        for kind in (1, 2):
            verify(COMPUTE.replace("type=4", f"type={kind}") + VIRGL, physical=True)
        with self.assertRaises(RuntimeError):
            verify(COMPUTE.replace("type=4", "type=3") + VIRGL, physical=True)

    def test_no_venus_fallback(self):
        verify(VIRGL, virgl_only=True)
        with self.assertRaises(RuntimeError):
            verify(VIRGL)
        with self.assertRaises(RuntimeError):
            verify(COMPUTE + VIRGL, virgl_only=True)
