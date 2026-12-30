"""Normal dependency edges and link-time checks for the two kernel builds."""
import unittest
from unittest.mock import patch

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
    def test_cpu_dispatch_follows_each_uefi_target(self):
        for soft in (False, True):
            with self.subTest(software_sha=soft):
                normal = "sha2 v0.10.9 [oid]\n"
                forced = "sha2 v0.10.9 [force-soft,oid] (*)\n"
                tree = TREE + (forced if soft else normal)
                firmware.check_graph(tree, "orbita-kernel", software_sha=soft)
                for bad in (TREE, tree + (normal if soft else forced)):
                    with self.assertRaisesRegex(ValueError, "sha2"):
                        firmware.check_graph(bad, "orbita-kernel", software_sha=soft)

    def test_dex_checksum_policy_is_independent_and_checks_duplicate_edges(self):
        for profile in ("desktop", "desktop-sse2", "phone"):
            package, _ = firmware.TARGETS[profile]
            normal = "sha1 v0.10.6 []\n"
            forced = "sha1 v0.10.6 [force-soft] (*)\n"
            feature = "force-soft" if profile == "desktop" else ""
            tree = TREE.replace("orbita-kernel", package) + f"sha2 v0.10.9 [{feature}]\n"
            correct, wrong = (normal, forced) if profile == "desktop-sse2" else (forced, normal)
            base = "" if profile == "desktop-sse2" else "force-soft,"
            assembly = f"sha1 v0.10.6 [{base}asm]\n"
            external = f"sha1 v0.10.6 [{base}sha1-asm]\n"
            for suffix in ("", wrong, correct + wrong, assembly, external):
                with self.subTest(profile=profile, edges=suffix), \
                        patch.object(firmware.subprocess, "check_output", return_value=tree + suffix), \
                        self.assertRaisesRegex(ValueError, "sha1"):
                    firmware.graph(profile)

    def test_graph_disables_cargo_colour_even_when_forced_by_ci(self):
        for profile, (package, target) in firmware.TARGETS.items():
            feature = "force-soft" if profile == "desktop" else ""
            output = TREE.replace("orbita-kernel", package) + f"sha2 v0.10.9 [{feature}]\n"
            dex = "" if profile == "desktop-sse2" else "force-soft"
            output += f"sha1 v0.10.6 [{dex}]\n"
            with self.subTest(profile=profile), patch.dict("os.environ", CARGO_TERM_COLOR="always"), \
                    patch.object(firmware.subprocess, "check_output", return_value=output) as cargo:
                firmware.graph(profile)
                command = cargo.call_args.args[0]
                self.assertEqual(command[command.index("--color") + 1], "never")
                self.assertEqual(command[command.index("--target") + 1], target)
                self.assertEqual(command[command.index("-p") + 1], package)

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
