"""Pair supervisor tests. QEMU boot and GUI actions have separate smoke tests."""
import asyncio
from copy import deepcopy
import io
import json
import os
from pathlib import Path
import stat
import struct
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

if os.name != "posix":
    raise unittest.SkipTest("VM pairs require local Unix sockets")
if __package__:
    from . import orbita_pair as cli, orbita_pair_guest as guests
    from . import orbita_pair_profile as profiles, orbita_pair_qmp as monitor
    from . import orbita_pair_scenario as scenario, orbita_nearby as link
else:
    import orbita_pair as cli
    import orbita_pair_guest as guests
    import orbita_pair_profile as profiles
    import orbita_pair_qmp as monitor
    import orbita_pair_scenario as scenario
    import orbita_nearby as link


TOOLS = profiles.ROOT / "tools/orbita-vm"


class Scratch:
    def create(self):
        temp = tempfile.TemporaryDirectory(prefix="orb-pair-")
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name)
        self.root = self.home / "A B"

    def settings(self, *flags):
        args = cli.parse(["init", str(self.root), "--disk", "16", *map(str, flags)])
        return profiles.settings(args)


class Profile(Scratch, unittest.TestCase):
    def setUp(self):
        self.create()

    def test_templates_validate_and_select_independent_phones_and_desktops(self):
        for name, kinds in (("phones", ("arm64", "arm64")), ("mixed", ("arm64", "phone")),
                            ("desktop", ("desktop", "arm64"))):
            result = self.settings("--profile", TOOLS / "profiles" / (name + ".json"),
                                   "--ram", 768, "--a-image", self.home / "one")
            self.assertEqual((result["a"]["kind"], result["b"]["kind"]), kinds)
            self.assertEqual(result["a"]["image"], str(self.home / "one"))
            self.assertNotEqual(result["b"]["image"], result["a"]["image"])
            self.assertEqual(result["b"]["ram_mib"], 768)
        base = self.settings("--a", "phone", "--b", "desktop", "--usb", "off")
        self.assertFalse(base["usb"])
        self.assertEqual(base["a"]["kind"], "phone")
        self.assertEqual(base["b"]["battery"], "none")
        self.assertRaises(ValueError, self.settings, "--profile",
                          TOOLS / "profiles/phones.json", "--a", "desktop")

    def test_a_valid_disk_is_never_reinitialized_and_damaged_b_is_not_silently_rebuilt(self):
        data = self.settings()
        profiles.provision(self.root, data)
        self.assertEqual(profiles.load(self.root)[0], data)
        a, b = (self.root / slot / "disk.img" for slot in link.SLOTS)
        self.assertNotEqual(a.stat().st_ino, b.stat().st_ino)
        self.assertEqual(stat.S_IMODE(a.stat().st_mode), 0o600)
        with b.open("r+b") as out:
            out.write(b"invalid!")
        self.assertRaises(ValueError, profiles.load, self.root)
        self.assertRaises(ValueError, profiles.provision, self.root, data)
        with b.open("rb") as source:
            self.assertEqual(source.read(8), b"invalid!")
        with a.open("rb") as source:
            self.assertEqual(source.read(8), b"ORBFS1\0\0")

    def test_directory_permissions_aliases_and_hard_links_fail_before_opening_qemu(self):
        data = self.settings()
        self.root.mkdir(mode=0o755)
        self.root.chmod(0o755)
        self.assertRaises(ValueError, profiles.provision, self.root, data)
        self.root.chmod(0o700)
        profiles.provision(self.root, data)
        a = self.root / "a/disk.img"
        b = self.root / "b/disk.img"
        b.unlink()
        b.symlink_to(a)
        self.assertRaises(ValueError, profiles.load, self.root)
        b.unlink()
        os.link(a, b)
        self.assertRaises(ValueError, profiles.load, self.root)
        outside = self.home / "target"
        outside.write_bytes(b"not a log")
        log = self.root / "a/qemu.log"
        log.symlink_to(outside)
        self.assertRaises(ValueError, guests.rotate, log)
        self.assertEqual(outside.read_bytes(), b"not a log")

    def test_duplicate_keys_numeric_bools_and_unknown_properties_are_errors(self):
        bad = self.home / "bad.json"
        bad.write_text('{"version":1,"version":1}')
        self.assertRaises(ValueError, profiles.read_json, bad)
        for key, value in (("cpus", True), ("cpus", 5), ("ram_mib", 383),
                           ("disk_mib", 257), ("image", "../bad.efi"),
                           ("camera", "webcam"), ("sim", "unknown"), ("boot_args", ["-net"])):
            data = self.settings()
            data["a"][key] = value
            self.assertRaises(ValueError, profiles.validate_profile, data)
        self.assertFalse(self.root.exists())

    def test_builds_isolated_commands_with_one_controller_and_no_external_network(self):
        arm = self.home / "phone.Image"
        header = bytearray(4096)
        struct.pack_into("<QQQ", header, 8, 0x80000, 4096, 2)
        header[56:60] = b"ARM\x64"
        arm.write_bytes(header)
        efi = self.home / "phone.efi"
        efi.write_bytes(b"MZ" + bytes(64))
        data = self.settings("--b", "phone", "--a-image", arm, "--b-image", efi)
        profiles.provision(self.root, data)
        _, roles = profiles.load(self.root)
        patches = {"ORBITA_VM_OVMF_CODE": str(efi), "ORBITA_VM_OVMF_VARS": str(efi),
                   "ORBITA_PAIR_PACKAGES": str(self.home / "missing.img")}
        with patch.dict(os.environ, patches), patch.object(guests.shutil, "which", return_value="/qemu"):
            for slot, role in roles.items():
                work = self.root / slot / "test"
                work.mkdir()
                radio = guests.Modem(role)
                sensor = guests.sensors.Sensors()
                try:
                    args = guests.launch_command(self.root, slot, role, work, [radio, sensor], True)
                finally:
                    radio.close()
                    sensor.close()
                self.assertEqual(sum("max_ports=5" in arg for arg in args), 1)
                self.assertIn("none", [args[args.index("-nic") + 1]])
                self.assertNotIn("-netdev", args)
                self.assertNotIn("-virtfs", args)
                self.assertIn("unix:../qmp.sock,server=on,wait=off", args)
                self.assertTrue(any(f"/run/{slot}.sock" in arg for arg in args))
                self.assertEqual(sum("name=org.orbita." in arg for arg in args), 3)
                self.assertTrue(any("nr=4,name=org.orbita.nearby.v1" in arg for arg in args))
                if slot == "a":
                    self.assertIn("virtio-serial-device,id=handset,max_ports=5", args)
                    self.assertTrue(any("/a/disk.img" in arg for arg in args))
                else:
                    self.assertIn("virtio-serial-pci,id=handset,max_ports=5", args)
                    self.assertTrue(any("../disk.img" in arg for arg in args))
                    self.assertEqual((work / "esp/EFI/BOOT/BOOTX64.EFI").read_bytes(), efi.read_bytes())

    def test_hold_uses_the_same_display_limits_as_a_tap(self):
        for kind, size in (("arm64", []), ("phone", []), ("desktop", ["800", "600"])):
            coords = ["80", "250", *size]
            self.assertEqual(monitor.validate(["hold", *coords], kind),
                             ("hold", monitor.validate(["tap", *coords], kind)[1]))
        for args in (["480", "52"], ["0", "-5"], ["80", "52", "123456"]):
            self.assertRaises(ValueError, monitor.validate, ["hold", *args], "arm64")

    def test_scenario_validation_is_atomic_and_has_no_shell_or_arbitrary_qmp(self):
        for name in ("mobile", "cable"):
            plan = scenario.load(TOOLS / "scenarios" / (name + ".json"))
            self.assertTrue(scenario.dispatch(self.root, plan, check=True)["validated"])
        template = {"at_ms": 1, "guest": "a", "event": "battery", "args": ["19+"]}
        for update in (dict(event="exec"), dict(event="qmp", args=["quit"]),
                       dict(at_ms=False), dict(guest="all"), dict(args=["1000"]),
                       dict(args=["20\nstop all"]), dict(event="button", args=["erase"])):
            self.assertRaises(ValueError, scenario.command, {**template, **update})
        ordered = self.home / "order.json"
        ordered.write_text(json.dumps({"version": 1, "steps": [template, {**template, "at_ms": 0}]}))
        self.assertRaises(ValueError, scenario.load, ordered)
        self.assertRaises(ValueError, monitor.validate, ["quit"], "arm64")
        self.assertRaises(ValueError, monitor.validate, ["tap", "-1", "42"], "arm64")
        self.assertRaises(ValueError, monitor.validate, ["tap", "23", "42"], "desktop")
        self.assertEqual(monitor.validate(["tap", "479", "1039"], "arm64")[1][0], (32767, 32767))


class Management(Scratch, unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.create()
        data = self.settings()
        profiles.provision(self.root, data)
        _, roles = profiles.load(self.root)
        self.lab = await cli.Lab(self.root, data, roles, True).__aenter__()
        for guest in self.lab.guests.values():
            guest.process = SimpleNamespace(poll=lambda: None, pid=1)
            guest.modem = guests.Modem(guest.profile)
            guest.modem.radio.output = io.BytesIO()
            guest.sensors = guests.sensors.Sensors()

    async def asyncTearDown(self):
        for guest in self.lab.guests.values():
            guest.process = None
            guest.modem.close()
            guest.sensors.close()
        await self.lab.close()

    async def control(self, cmd):
        return await asyncio.to_thread(link.control, self.root / "run", cmd)

    async def test_cable_and_synthetic_events_target_only_the_selected_vm(self):
        a, b = (self.lab.guests[s] for s in link.SLOTS)
        self.assertTrue((await self.control("event a battery 53+"))["ok"])
        self.assertEqual(a.modem.radio.battery, (53, True))
        self.assertEqual(b.modem.radio.battery, (61, True))
        self.assertTrue((await self.control("event b signal 17"))["ok"])
        self.assertEqual(a.modem.radio.signal, 18)
        self.assertEqual(b.modem.radio.signal, 17)
        self.assertTrue((await self.control("event b ring +10000000001"))["ok"])
        self.assertIsNone(a.modem.radio.phase)
        self.assertIsNotNone(b.modem.radio.phase)
        self.assertNotIn("10000000001", str(await self.control("status")))
        self.assertTrue((await self.control("event b hangup"))["ok"])
        before = deepcopy(a.sensors.data)
        self.assertTrue((await self.control("event b pose left"))["ok"])
        self.assertEqual(a.sensors.data, before)
        self.assertNotEqual(a.sensors.data, b.sensors.data)
        self.assertFalse((await self.control("usb off"))["usb"])
        self.assertTrue((await self.control("usb on"))["usb"])
        self.assertIn("error", await self.control("event a invalid"))
        self.assertIn("error", await self.control("qmp b unsafe"))

    async def test_qmp_client_negotiates_and_filters_notifications(self):
        folder = self.root / "b"
        calls = []

        async def peer(reader, writer):
            writer.write(b'{"QMP":{}}\r\n')
            while data := await reader.readline():
                request = json.loads(data)
                calls.append(request)
                writer.write(b'{"event":"RESUME"}\r\n{"return":{"running":true}}\r\n')
                await writer.drain()
            writer.close()
            await writer.wait_closed()

        async with await asyncio.start_unix_server(peer, path=str(folder / "qmp.sock")):
            self.assertTrue((await self.control("qmp b status"))["running"])
            self.assertEqual([obj["execute"] for obj in calls], ["qmp_capabilities", "query-status"])
            self.assertTrue((await self.control("qmp b tap 20 300"))["ok"])
            self.assertEqual([obj["execute"] for obj in calls[-2:]],
                             ["input-send-event", "input-send-event"])
            self.assertTrue(calls[-2]["arguments"]["events"][-1]["data"]["down"])
            self.assertFalse(calls[-1]["arguments"]["events"][-1]["data"]["down"])
            tap = [c["arguments"] for c in calls[-2:]]
            self.assertTrue((await self.control("qmp b hold 20 300"))["ok"])
            self.assertEqual(tap, [c["arguments"] for c in calls[-2:]])


if __name__ == "__main__":
    unittest.main()
