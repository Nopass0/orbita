import unittest
from unittest.mock import patch

try:
    import orbita_haptics as h
except ModuleNotFoundError:
    from scripts import orbita_haptics as h


def command(seq, duration=0, amplitude=0, action=0):
    return h.REQUEST.pack(b"OHV1", seq, duration, amplitude, action)


class HapticMotor(unittest.TestCase):
    def test_one_shot_expires_by_itself_and_immediate_cancel_is_idempotent(self):
        sim = h.Haptics()
        self.assertEqual(sim.reply(command(1)), h.REPLY.pack(b"OHR1", 1, 1, 2))
        with patch.object(h.time, "monotonic", return_value=10.) as now:
            self.assertEqual(sim.reply(command(2, 80, 150, 1)), h.REPLY.pack(b"OHR1", 2, 1, 2))
            self.assertTrue(sim.active)
            now.return_value += .081
            self.assertFalse(sim.active)
            sim.reply(command(3, 250, 0, 1))
            for i in (4, 5):
                sim.reply(command(i, action=2))
                self.assertFalse(sim.active)
        self.assertEqual(sim.pulses, [(80, 150), (250, None)])
        self.assertEqual((sim.queries, sim.cancels), (1, 2))

    def test_fixed_and_missing_motors_never_claim_playback(self):
        sim = h.Haptics(variable=False)
        self.assertEqual(sim.reply(command(1, 80, 20, 1)), h.REPLY.pack(b"OHR1", 1, 0, 1))
        sim.present = False
        self.assertEqual(sim.reply(command(2, 80, 0, 1)), h.REPLY.pack(b"OHR1", 2, 0, 0))
        self.assertEqual(sim.pulses, [])
        self.assertFalse(sim.active)
        sim.present = True
        self.assertEqual(sim.reply(command(3, 80, 0, 1)), h.REPLY.pack(b"OHR1", 3, 1, 1))
        self.assertEqual(sim.pulses, [(80, None)])

    def test_bad_control_messages_are_rejected_without_an_effect(self):
        sim = h.Haptics()
        sim.reply(command(1))
        for bad in [b"", command(0), command(1, 200, 10, 1), command(2, 251, 1, 1),
                    command(3, 1, 0, 0), command(4, 0, 0, 1), command(5, 0, 1, 2),
                    command(6, 1, 2, 3), b"bad!" + command(7)[4:]]:
            with self.assertRaises(ValueError):
                sim.reply(bad)
        self.assertEqual(sim.pulses, [])
        self.assertEqual(sim.cancels, 0)
        for invalid in [0, 5]:
            with self.assertRaises(ValueError):
                h.Haptics(number=invalid)

    def test_partial_reads_and_writes_never_duplicate_a_pulse(self):
        sim = h.Haptics()

        class Pipe:
            data = command(9) + command(10, 30, 2, 1)
            out = b""

            def read(self, n):
                part = self.data[:min(n, 2)]
                self.data = self.data[len(part):]
                return part

            def write(self, data):
                self.out += bytes(data[:3])
                return min(3, len(data))

            def flush(self):
                pass

        pipe = Pipe()
        sim.serve(pipe)
        self.assertEqual(pipe.out, b"".join(h.REPLY.pack(b"OHR1", s, 1, 2) for s in (9, 10)))
        self.assertEqual(sim.pulses, [(30, 2)])
        self.assertFalse(sim.active)


if __name__ == "__main__":
    unittest.main()
