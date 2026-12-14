from pathlib import Path
import runpy
import unittest

validate = runpy.run_path(str(Path(__file__).with_name("check-live-xhci.py")))["validate"]
INVENTORY = "  pci xhci 0000:00:02.0 1b36:000d mmio64 BAR0=0xc000004000 (inventory only)\r\n"
XHCI = ("  pci #002 00:02.0 vendor=1b36 device=000d class=usb-controller (0c:03) "
        "msix bar0=Mmio64@0xc000004000\r\n")
EHCI = ("  pci #003 00:03.0 vendor=8086 device=24cd class=usb-controller (0c:03) "
        "bar0=Mmio32@0x810a1000\r\n")
LIVE = "Orbita OS: live USB (RAM-only; storage drivers disabled, changes are not saved)\r\n"
DESKTOP = "Orbita OS: gui first frame (software)\r\n"


def complete_boot(rows):
    return iter((*rows, LIVE, DESKTOP))


class LiveXhciContract(unittest.TestCase):
    def test_allows_inventory_with_ehci(self):
        validate(complete_boot((XHCI, EHCI, INVENTORY)))

    def test_all_modes_require_ordered_unique_boot_markers(self):
        profiles = (
            ((XHCI, EHCI, INVENTORY), {}),
            ((EHCI,), {"ehci_only": True}),
            ((XHCI, INVENTORY), {"xhci_only": True}),
        )
        for rows, mode in profiles:
            for tail in ((), (LIVE,), (DESKTOP,), (DESKTOP, LIVE),
                         (LIVE, DESKTOP, DESKTOP), (LIVE, LIVE, DESKTOP)):
                with self.subTest(mode=mode, tail=tail):
                    with self.assertRaisesRegex(ValueError, "one RAM-only boot followed"):
                        validate(iter((*rows, *tail)), **mode)
            validate(complete_boot(rows), **mode)

    def test_boot_evidence_cannot_arrive_after_the_first_frame(self):
        for rows, mode in (
            ((XHCI, EHCI, INVENTORY), {}),
            ((EHCI,), {"ehci_only": True}),
            ((XHCI, INVENTORY), {"xhci_only": True}),
        ):
            for index, late in enumerate(rows):
                with self.subTest(mode=mode, late=late):
                    remaining = rows[:index] + rows[index + 1:]
                    with self.assertRaisesRegex(ValueError, "inventory after the first frame"):
                        validate(iter((*remaining, LIVE, DESKTOP, late)), **mode)

    def test_requires_exact_inventory(self):
        for replacement in ("", INVENTORY.replace("1b36:000d", "1033:0194"),
                            INVENTORY.replace("c000004000", "0"), INVENTORY * 2):
            with self.subTest(replacement=replacement):
                with self.assertRaises(ValueError):
                    validate(complete_boot((XHCI, EHCI, *replacement.splitlines(keepends=True))))

    def test_rejects_every_extended_marker_even_with_inventory(self):
        for marker in ("firmware probe", "post-firmware", "page-root audit",
                       "PAT entry audit", "MTRR default audit"):
            with self.subTest(marker=marker):
                with self.assertRaisesRegex(ValueError, "beyond inventory"):
                    validate(complete_boot((XHCI, EHCI, INVENTORY, f"Orbita OS: xhci {marker}: report\n")))

    def test_ehci_only_requires_a_completed_boot_and_no_xhci(self):
        live = "Orbita OS: live USB (RAM-only; storage drivers disabled, changes are not saved)\r\n"
        desktop = "Orbita OS: gui first frame (software)\r\n"
        validate(iter((live, EHCI, desktop)), ehci_only=True)
        for lines in ((EHCI, desktop), (live, EHCI), (live, EHCI, desktop, desktop),
                      (live, EHCI, XHCI, desktop), (live, EHCI, INVENTORY, desktop),
                      (live, EHCI, "Orbita OS: xhci post-firmware: report\n", desktop)):
            with self.subTest(lines=lines), self.assertRaises(ValueError):
                validate(iter(lines), ehci_only=True)

    def test_xhci_only_requires_a_completed_boot_and_matching_bar(self):
        live = "Orbita OS: live USB (RAM-only; storage drivers disabled, changes are not saved)\n"
        desktop = "Orbita OS: gui first frame (software)\n"
        valid = (live, XHCI, INVENTORY, desktop)
        validate(iter(valid), xhci_only=True)
        for lines in ((XHCI, INVENTORY, desktop), (live, XHCI, INVENTORY),
                      (live, XHCI, INVENTORY, desktop, desktop),
                      (live, XHCI, EHCI, INVENTORY, desktop),
                      (live, XHCI.replace("Mmio64", "Mmio32"), INVENTORY, desktop),
                      (live, XHCI, INVENTORY, "Orbita OS: xhci PAT entry audit: result\n", desktop)):
            with self.subTest(lines=lines), self.assertRaises(ValueError):
                validate(iter(lines), xhci_only=True)
        with self.assertRaises(ValueError):
            validate(iter(valid), xhci_only=True, ehci_only=True)

    def test_requires_the_second_controller(self):
        with self.assertRaises(ValueError):
            validate(complete_boot((XHCI, INVENTORY)))

    def test_checks_the_matching_slot_and_address_without_pinning_them(self):
        validate(complete_boot((
            XHCI.replace("00:02.0", "00:07.0").replace("c000004000", "c000008000"),
            EHCI, INVENTORY.replace("00:02.0", "00:07.0").replace("c000004000", "c000008000"),
        )))
        for wrong in (
            XHCI.replace("00:02.0", "00:07.0"),
            XHCI.replace("c000004000", "c000008000"),
            XHCI.replace("Mmio64", "Mmio32"),
            XHCI.rstrip() + " bar0=Mmio64@0xc000004000\n",
            XHCI.replace("00:02.0", "00:3f.0"),
        ):
            with self.subTest(wrong=wrong), self.assertRaises(ValueError):
                validate(complete_boot((wrong, EHCI, INVENTORY)))

    def test_rejects_another_usb_family(self):
        with self.assertRaisesRegex(ValueError, "one QEMU xHCI and one QEMU EHCI"):
            validate(complete_boot((XHCI, EHCI.replace("8086", "1033"), INVENTORY)))

    def test_rejects_the_same_slot_twice(self):
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            validate(complete_boot((XHCI, EHCI.replace("00:03.0", "00:02.0"), INVENTORY)))
