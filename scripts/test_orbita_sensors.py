"""Verify the portable launcher's sensor protocol without a running guest."""
from io import BytesIO
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib

try:
    import orbita_devices as device
    import orbita_camera
    from orbita_sensors import Sensors
except ModuleNotFoundError:
    from scripts import orbita_devices as device, orbita_camera
    from scripts.orbita_sensors import Sensors

ROOT = Path(__file__).resolve().parent
Q = b"OSQ1\x01\0\0\0"


class Fragmented:
    def __init__(self, data):
        self.reader = BytesIO(data)
        self.writer = BytesIO()

    def read(self, n):
        return self.reader.read(min(3, n))

    def write(self, b):
        return self.writer.write(b[:9])

    def flush(self):
        pass


class SensorTests(unittest.TestCase):
    def test_pose_snapshot_checksum_and_reset(self):
        hub = Sensors("right")
        packet = hub.reply(Q)
        self.assertEqual(len(packet), 64)
        self.assertEqual(struct.unpack_from("<4sIHhhh", packet), (b"OSN1", 1, 511, 1000, 0, 0))
        self.assertEqual(packet[48:60], bytes(12))
        self.assertEqual(struct.unpack_from("<I", packet, 60)[0], zlib.crc32(packet[:60]))
        self.assertTrue(hub.update("tilt -90 0"))
        self.assertEqual(struct.unpack_from("<hhh", hub.reply(Q), 10), (-1000, 0, 0))
        self.assertTrue(hub.update("none"))
        self.assertEqual(hub.reply(Q)[8:60], bytes(52))
        self.assertTrue(hub.update("reset"))
        self.assertEqual(hub.reply(Q), Sensors().reply(Q))

    def test_partial_requests_and_event_consumption(self):
        hub = Sensors()
        hub.ticket = 255
        for _ in range(16):
            self.assertTrue(hub.update("button up"))
        self.assertFalse(hub.update("button down"))
        with self.assertRaises(ValueError):
            hub.reply(b"OSQ1\0\0\0\0")
        with self.assertRaises(ValueError):
            hub.reply(b"OCR1\x01\0\0\0")
        link = Fragmented(b"".join(struct.pack("<4sI", b"OSQ1", k) for k in range(1, 18)) + Q[:5])
        hub.serve(link)
        result = link.writer.getvalue()
        self.assertEqual(len(result), 17 * 64)
        for i in range(16):
            self.assertEqual(struct.unpack_from("<I", result, i*64+4)[0], i+1)
            self.assertEqual(result[i*64+42:i*64+44], bytes([i, 2]))
        self.assertEqual(result[-22:-20], bytes(2))

    def test_position_stays_private_and_invalid_updates_are_atomic(self):
        hub = Sensors()
        self.assertTrue(hub.update("location -11.000027 180 -5"))
        self.assertTrue(hub.update("temperature -13"))
        self.assertTrue(hub.update("humidity 307"))
        self.assertTrue(hub.update("gyro 1 -2 3"))
        self.assertTrue(hub.update("magnetic 90 80 -94"))
        before = hub.reply(Q)
        self.assertEqual(struct.unpack_from("<iii", before, 48), (-11000027, 180000000, -5))
        self.assertEqual(struct.unpack_from("<h", before, 34)[0], -13)
        self.assertEqual(struct.unpack_from("<H", before, 40)[0], 307)
        self.assertEqual(struct.unpack_from("<hhhhhh", before, 16), (1, -2, 3, 90, 80, -94))
        for command in ("", "location nan 0 0", "location 0 -181 0", "accel -16001 0 0",
                        "light 250001", "proximity -4", "humidity 1001", "temperature -801",
                        "pressure 150000", "gyro 4", "pose odd", "button clear", "sensor " * 80):
            self.assertFalse(hub.update(command), command)
            self.assertEqual(before, hub.reply(Q), command)
        self.assertTrue(hub.update("location off"))
        self.assertEqual(hub.reply(Q)[48:60], bytes(12))

    def test_one_controller_for_all_optional_ports(self):
        for modem in [False, True]:
            with tempfile.TemporaryDirectory() as tmp:
                hub = Sensors()
                cam = orbita_camera.Camera(ROOT.parent / "crates/orbita-ui/src/apps/video/spiral.avi")
                try:
                    args = device.arguments("stdio,id=at") if modem else []
                    args += hub.arguments(Path(tmp), modem)
                    args += cam.arguments(Path(tmp), True)
                    self.assertEqual(args.count("virtio-serial-pci,id=handset,max_ports=4"), 1)
                    for i, name in [(2, "org.orbita.sensors.v1"), (3, "org.orbita.camera.v1")]:
                        self.assertEqual(sum(f"nr={i},name={name}," in a for a in args), 1)
                finally:
                    cam.close()
                    hub.close()

    def test_modem_commands_only_change_local_state(self):
        radio = device.Modem()
        radio.output = BytesIO()
        for value in ("signal 19", "battery 30+", "sim 3g", "ring 55501"):
            self.assertTrue(radio.control(value))
        self.assertFalse(radio.control("ring 55502"))
        self.assertFalse(radio.control("sim 2g"))
        self.assertFalse(radio.control("signal 77"))
        self.assertTrue(radio.control("hangup"))
        self.assertIsNone(radio.phase)
        self.assertIn(b"NO CARRIER", radio.output.getvalue())
        self.assertEqual(radio.battery, (30, True))

    def test_unknown_and_duplicate_modes_never_spawn_qemu(self):
        for command in ("server --sensors", "phone --sensors=night --sensors", "desktop --sensors=bad",
                        "server --devices", "phone --smoke --devices"):
            result = subprocess.run([sys.executable, "-B", ROOT / "qemu-bundle.py", *command.split()],
                                    capture_output=True, timeout=4)
            self.assertEqual(result.returncode, 2)
            self.assertNotIn(b"OVMF_CODE", result.stderr)


if __name__ == "__main__":
    unittest.main()
