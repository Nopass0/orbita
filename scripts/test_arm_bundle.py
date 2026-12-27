"""Exercise the ARM64 bundle without a system emulator or a real disk."""
import hashlib
import os
from pathlib import Path
import runpy
import struct
import sys
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile

try:
    import orbita_arm as arm
except ModuleNotFoundError:
    from scripts import orbita_arm as arm


package = runpy.run_path(str(Path(__file__).with_name("package-arm.py")))


class Bundle(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory(prefix="orbita, test ")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.img = self.root / "test.Image"
        blob = bytearray(4096)
        struct.pack_into("<3Q", blob, 8, 0x80000, 8192, 2)
        blob[56:60] = b"ARM\x64"
        self.img.write_bytes(blob)
        self.state = self.root / "state"
        self.out = self.root / "phone.zip"

    def test_zip_contents_are_reproducible_and_exclude_sessions(self):
        arm.volume(self.state)
        assemble = package["assemble"]
        checksum = assemble(self.out, self.img)
        self.assertEqual(hashlib.sha256(self.out.read_bytes()).hexdigest(), checksum)
        self.assertEqual(checksum, assemble(self.root / "second.zip", self.img))
        with ZipFile(self.out) as archive:
            self.assertIsNone(archive.testzip())
            self.assertEqual(set(archive.namelist()), {
                "README.txt", "run.py", "orbita_devices.py", "orbita_disk.py",
                "orbita-phone-arm64.Image", "orbita_port.py", "orbita_sensors.py",
                "orbita_camera.py", "camera.mjpg",
            })
            self.assertEqual(archive.read("orbita-phone-arm64.Image"), self.img.read_bytes())
            self.assertEqual(archive.read("run.py"), Path(arm.__file__).read_bytes())
        with self.assertRaises(FileExistsError):
            assemble(self.out, self.img)
        self.assertEqual(hashlib.sha256(self.out.read_bytes()).hexdigest(), checksum)

    def test_rejects_host_code_before_creating_an_archive(self):
        blob = self.img.read_bytes()
        for marker in [b"orbita-compat/src/native/pie.rs", b"iced-x86"]:
            self.img.write_bytes(blob + marker)
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                package["assemble"](self.out, self.img)
            self.assertFalse(self.out.exists())

    def test_rejects_damaged_and_unrelated_images(self):
        blob = self.img.read_bytes()
        for offset, value in [(8, 0), (16, 1), (16, 200 * arm.MIB), (24, 9), (56, 0)]:
            mutated = bytearray(blob)
            struct.pack_into("<Q", mutated, offset, value)
            self.img.write_bytes(mutated)
            with self.assertRaises(ValueError):
                package["assemble"](self.out, self.img)
            self.assertFalse(self.out.exists())
        self.img.write_bytes(blob[:63])
        with self.assertRaises(ValueError):
            arm.image(self.img)

    def test_raster_measurements_require_a_complete_single_boot(self):
        summarize = runpy.run_path(str(Path(__file__).with_name("qemu-arm-raster.py")))["summarize"]
        raw = ("Orbita Phone ARM64 EL1\nARM64 CPUs online=4\n"
               "ARM64 raster start cpus=4 pixels=499200\nARM64 raster helpers=3 strips=8\n"
               f"ARM64 raster one us={list(range(24, 0, -1))}\n"
               f"ARM64 raster parallel us={list(range(2, 50, 2))}\n"
               "ARM64_RASTER_PASS count=24 warm=4 pixels=499200\n")
        self.assertEqual(summarize(raw, 4), {"one": (12.5, 23), "parallel": (25, 46)})
        for bad in (raw * 2, raw + "ARM64 panic", raw.replace("strips=8", "strips=0"),
                    raw.replace("24, 23", "23"), raw.replace("24, 23", "24, 0"),
                    raw.replace("499200", "499201"), raw.replace("online=4", "online=3")):
            with self.assertRaises(ValueError):
                summarize(bad, 4)

    def test_only_accepts_matching_ram_disk_and_guest_profile(self):
        disk = arm.volume(self.state)
        for ram in (384, 1024):
            cmd = arm.machine(sys.executable, ram, self.img, disk)
            self.assertEqual(cmd[cmd.index("-m") + 1], str(ram))
            self.assertEqual(cmd[cmd.index("-kernel") + 1], str(self.img.resolve()))
            self.assertIn("virt,gic-version=2,highmem=off", cmd)
            self.assertIn(str(disk.resolve()).replace(",", ",,"), cmd[cmd.index("-drive") + 1])
            self.assertNotIn("-netdev", cmd)
        for count in range(1, 5):
            cmd = arm.machine(sys.executable, 512, self.img, disk, count)
            self.assertEqual(cmd[cmd.index("-smp") + 1], str(count))
        for count in (0, 5, -2):
            with self.assertRaises(ValueError):
                arm.machine(sys.executable, 512, self.img, disk, count)
        for ram in (383, 1025):
            with self.assertRaises(ValueError):
                arm.machine(sys.executable, ram, self.img, disk)
        self.assertEqual(arm.network_args(False), ["-nic", "none"])
        self.assertIn("user,id=phone_net", arm.network_args(True))

    def test_private_peripherals_use_one_named_controller_and_leave_port_zero_unused(self):
        self.assertEqual(arm.peripheral_args(self.root), [])
        with self.assertRaises(ValueError):
            arm.camera_source([True, True])
        with self.assertRaises(ValueError):
            arm.camera_source([""])
        sensors = arm.orbita_sensors.Sensors("night")
        self.addCleanup(sensors.close)
        camera = arm.orbita_camera.Camera(arm.camera_source([True]))
        self.addCleanup(camera.close)
        command = arm.peripheral_args(self.root, "stdio,id=at,signal=off", sensors, camera)
        self.assertEqual(sum("virtio-serial-device" in item for item in command), 1)
        ports = [item for item in command if item.startswith("virtserialport,")]
        self.assertEqual(len(ports), 3)
        for i, name in enumerate(("modem.sim", "sensors", "camera"), 1):
            self.assertIn(f"nr={i},name=org.orbita.{name}.v1,", ports[i-1])
        self.assertFalse(any("virtconsole" in arg or "pci" in arg for arg in command))

    def test_existing_unknown_or_linked_disk_is_never_formatted(self):
        disk = arm.volume(self.state)
        self.assertEqual(arm.volume(self.state), disk)
        self.assertEqual(disk.stat().st_size, 64 * arm.MIB)
        with disk.open("r+b") as data:
            data.write(b"NotOrbFS")
        with self.assertRaises(ValueError):
            arm.volume(self.state)
        with disk.open("rb") as data:
            self.assertEqual(data.read(8), b"NotOrbFS")
        disk.write_bytes(b"private")
        with self.assertRaises(ValueError):
            arm.volume(self.state)
        self.assertEqual(disk.read_bytes(), b"private")

    @unittest.skipIf(os.name == "nt", "creating symlinks may require elevated rights")
    def test_rejects_linked_folders_and_files(self):
        other = self.root / "other"
        disk = arm.volume(other)
        self.state.symlink_to(other, target_is_directory=True)
        with self.assertRaises(ValueError):
            arm.volume(self.state)
        self.state.unlink()
        self.state.mkdir()
        alias = self.state / arm.VOLUME
        alias.symlink_to(disk)
        with self.assertRaises(ValueError):
            arm.volume(self.state)
        alias.unlink()
        os.link(disk, alias)
        with self.assertRaises(ValueError):
            arm.volume(self.state)


if __name__ == "__main__":
    unittest.main()
