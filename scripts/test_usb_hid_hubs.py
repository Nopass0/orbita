"""USB cascades, placement and retirement checks used by qemu-usb-hid.py."""
from pathlib import Path
import runpy
import unittest


scenario = runpy.run_path(str(Path(__file__).with_name("qemu-usb-hid.py")))


def removed(paths):
    return "".join(f"usb: detach port=6 downstream=3 slot={n} path={path}\n"
                   for n, path in enumerate(paths, 1))


class HubTest(unittest.TestCase):
    def test_paths_use_distinct_keyboard_branch_and_at_most_five_ports(self):
        self.assertEqual(scenario["hubs"](0), [])
        self.assertEqual(scenario["pointer_port"](0), "3")
        self.assertEqual(scenario["pointer_port"](1), "2.2")
        for depth in range(1, 6):
            hubs = scenario["hubs"](depth)
            self.assertEqual(len(hubs), depth)
            self.assertEqual(hubs[0], "2")
            self.assertNotIn("2.1", hubs)
            self.assertNotIn("2.5", hubs)
            port = scenario["pointer_port"](depth)
            self.assertEqual(port, hubs[-1] + ".2")
            self.assertEqual(port.count("."), depth)

    def test_branch_is_retired_leaf_first_with_sibling_keyboard_unchanged(self):
        check = scenario["check_branch_detach"]
        ordered = ["6.3.3.2", "6.3.3", "6.3"]
        check(removed(ordered), "6", 3)
        for wrong in (ordered[1:], ordered[:-1], list(reversed(ordered)),
                      ["6.1", *ordered], [*ordered, "6.3"], ["7.3.3.2", *ordered[1:]]):
            self.assertRaises(AssertionError, check, removed(wrong), "6", 3)
