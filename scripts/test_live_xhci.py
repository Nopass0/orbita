from pathlib import Path
import runpy
import unittest

validate = runpy.run_path(str(Path(__file__).with_name("check-live-xhci.py")))["validate"]
INVENTORY = "  pci xhci 0000:00:02.0 1b36:000d mmio64 BAR0=0xc000004000 (inventory only)\r\n"
USB = "  pci class=usb-controller (0c:03)\r\n"


class LiveXhciContract(unittest.TestCase):
    def test_allows_inventory_with_ehci(self):
        validate(iter((USB, USB, INVENTORY)))

    def test_requires_exact_inventory(self):
        for replacement in ("", INVENTORY.replace("1b36:000d", "1033:0194"),
                            INVENTORY.replace("c000004000", "0"), INVENTORY * 2):
            with self.subTest(replacement=replacement):
                with self.assertRaises(ValueError):
                    validate(iter((USB, USB, *replacement.splitlines(keepends=True))))

    def test_rejects_every_extended_marker_even_with_inventory(self):
        for marker in ("firmware probe", "post-firmware", "page-root audit",
                       "PAT entry audit", "MTRR default audit"):
            with self.subTest(marker=marker):
                with self.assertRaisesRegex(ValueError, "beyond inventory"):
                    validate(iter((USB, USB, INVENTORY, f"Orbita OS: xhci {marker}: report\n")))

    def test_requires_the_second_controller(self):
        with self.assertRaises(ValueError):
            validate(iter((USB, INVENTORY)))
