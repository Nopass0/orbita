"""Normal dependency edges and link-time checks for the two kernel builds."""
import unittest

try:
    import check_firmware_sources as firmware
except ModuleNotFoundError:
    from scripts import check_firmware_sources as firmware


TREE = """orbita-kernel v0.1.0 (/build/orbita kernel) [v8-browser]
orbita-compat v0.1.0 (C:\\Orbita\\crates) [storage]
object v0.41.1 [coff,pe,read_core,unaligned]
orbita-linux-abi v0.1.0 (/build/orbita) [desktop-profile]
object v0.41.1 [coff,pe,read_core,unaligned] (*)
"""


class SourceBoundary(unittest.TestCase):
    def test_check_all_normal_edges_and_require_a_complete_graph(self):
        firmware.check_graph(TREE, "orbita-kernel")
        for invalid in ("", "tree output\n" + TREE,
                        TREE.replace("orbita-compat", "other"),
                        TREE.replace("orbita-kernel", "orbita-handset"),
                        TREE.replace("object", "unexpected"),
                        TREE.replace("coff,pe", "coff,elf,pe"),
                        TREE.replace("desktop-profile", "tools"),
                        TREE + "object v0.40.0 [elf,pe]\n",
                        TREE + "iced-x86 v1.22.0 [decoder]\n"):
            with self.subTest(tree=invalid), self.assertRaises(ValueError):
                firmware.check_graph(invalid, "orbita-kernel")

    def test_deny_linked_code_but_allow_rejections(self):
        good = b"\x7fELF\x00/pkg/elf.orbpkg\x00ORBIMG\x02\x01"
        firmware.inspect(good)
        for marker in firmware.DECODER + firmware.IMPORTER:
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                firmware.inspect(good + marker)


if __name__ == "__main__":
    unittest.main()
