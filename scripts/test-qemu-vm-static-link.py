"""Host-only guards for the evidence accepted by the reference boot harness."""
from pathlib import Path
import runpy
import tempfile
import unittest

h = runpy.run_path(str(Path(__file__).with_name("qemu-vm-static-link.py")))
SERVER_MAC = h["ROLES"]["server"][1]
CLIENT_MAC = h["ROLES"]["client"][1]


def transcript(role, headless=False):
    suffix, mac = h["ROLES"][role]
    lines = [h["ENTRY"]]
    if headless:
        lines.append("Orbita OS: headless profile skips UEFI GOP")
    lines.extend([
        "Orbita OS: boot services exited",
        "Orbita OS: vfs bridge up, /bin visible to shell (3 entries)",
        f"Orbita OS: e1000 up at 00:03.0 mac={mac} io=0x0000 link=true",
        f"Orbita OS: VM link role={role} ip=10.77.0.{suffix}/24 gateway=none dhcp=off",
        h["HEADLESS"] if headless else h["GUI"],
    ])
    return ("\r\n".join(lines) + "\r\n").encode()


class BootEvidence(unittest.TestCase):
    def ready(self, raw, role="server", headless=True):
        return h["boot_role_ready"](raw, role, h["ROLES"][role][1], True, headless)

    def test_accepts_separate_headless_and_graphical_guests(self):
        self.assertTrue(self.ready(transcript("server", headless=True)))
        self.assertTrue(self.ready(transcript("client"), role="client", headless=False))
        self.assertTrue(self.ready(transcript("server"), headless=False))

    def test_rejects_server_graphics_client_headless_and_no_gop_failure(self):
        for raw, role, headless in [
            (transcript("server"), "server", True),
            (transcript("client", headless=True), "client", False),
            ((h["NO_GOP"] + "\r\n").encode(), "server", True),
        ]:
            with self.subTest(role=role, headless=headless), self.assertRaises(ValueError):
                self.ready(raw, role, headless)

    def test_requires_exact_mac_link_addresses_and_distinct_roles(self):
        good = transcript("server", headless=True)
        for altered in [
            good.replace(SERVER_MAC.encode(), CLIENT_MAC.encode()),
            good.replace(b"link=true", b"link=false"),
            transcript("client", headless=True),
        ]:
            with self.assertRaises(ValueError):
                self.ready(altered)
        self.assertFalse(self.ready(good.replace(b"10.77.0.1/24", b"10.77.0.2/24")))

    def test_no_gop_marker_without_exit_services_and_disk_bridge_is_not_enough(self):
        good = transcript("server", headless=True)
        for omit in (b"boot services exited", b"vfs bridge up", b"headless profile skips UEFI GOP"):
            raw = b"\n".join(line for line in good.split(b"\n") if omit not in line)
            with self.assertRaises(ValueError):
                self.ready(raw)

    def test_disallows_late_fault_reboot_or_dhcp(self):
        good = transcript("server", headless=True)
        for line in (h["ENTRY"], "PANIC: late", "Exception Type", "dhcp discover sent"):
            with self.assertRaises(ValueError):
                self.ready(good + (line + "\n").encode())

    def test_incomplete_or_premature_marker_cannot_pass(self):
        good = transcript("server", headless=True)
        self.assertFalse(self.ready(good.rstrip(b"\r\n")))
        reordered = (good.splitlines()[-1] + b"\n" + b"\n".join(good.splitlines()[:-1]) + b"\n")
        with self.assertRaises(ValueError):
            self.ready(reordered)

    def test_package_proof_requires_ring3_not_only_legacy_output(self):
        base = transcript("server", headless=True).decode().splitlines()
        ready = base.pop()
        prefix = base + [h["HELLO"], h["RING3_GUARD"]]
        for mid, finish, okay in [
            ([h["HELLO"], h["HELLO_EXIT"]], [ready], True),
            ([h["HELLO_EXIT"]], [ready], False),
            ([h["HELLO"], h["HELLO_EXIT"], h["HELLO_EXIT"]], [ready], False),
            ([ready, h["HELLO"], h["HELLO_EXIT"]], [], False),
        ]:
            raw = ("\n".join(prefix + mid + finish) + "\n").encode()
            if okay:
                self.assertTrue(h["boot_role_ready"](raw, "server", SERVER_MAC, True, True, True))
            else:
                with self.assertRaises(ValueError):
                    h["boot_role_ready"](raw, "server", SERVER_MAC, True, True, True)

    def test_desktop_never_loads_the_server_fixture_when_explicitly_isolated(self):
        base = transcript("client")
        check = h["boot_role_ready"]
        self.assertTrue(check(base, "client", CLIENT_MAC, True, False, forbid_fixture=True))
        for line in (h["HELLO"], h["HELLO_EXIT"], "Orbita OS: autorun candidate /pkg/hello.orbpkg"):
            with self.subTest(line=line), self.assertRaisesRegex(ValueError, "server-only package"):
                check(base + (line + "\r\n").encode(), "client", CLIENT_MAC, True, False, forbid_fixture=True)

    def test_limited_exact_serial_snapshot(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "serial"
            self.assertEqual(h["serial_snapshot"](path), b"")
            path.write_bytes(b"serial\r\n\xff")
            self.assertEqual(h["serial_snapshot"](path), b"serial\r\n\xff")
            path.write_bytes(b"0" * (h["MAX_SERIAL"] + 1))
            with self.assertRaises(ValueError):
                h["serial_snapshot"](path)


if __name__ == "__main__":
    unittest.main()
