from pathlib import Path
import runpy
import unittest


stream = runpy.run_path(str(Path(__file__).with_name("qemu-http-stream.py")))


class DocumentTests(unittest.TestCase):
    def test_each_body_has_a_distinct_trailer_and_length(self):
        for i in range(1, 9):
            body = stream["document"](i)
            self.assertEqual(len(body), 1024 * 1024 + i)
            self.assertIn(f"stream-finished-{i}".encode(), body[-64:])

    def test_partial_response_or_stale_trailer_does_not_count(self):
        one = "GET 200  123 ms  1048577 B  document\nlog stream-finished-1\ndesktop job browser exit=0"
        two = "GET 200  207 ms  1048578 B  document\nlog stream-finished-2\ndesktop job browser exit=0"
        self.assertEqual(stream["timings"](one + two, 2), [123, 207])
        for bad in [one, one + one, one + two.replace("1048578", "925300"),
                    one + two.replace("finished-2", "finished-1"), one + two.replace("200", "404"),
                    one + two.replace("log ", "error "),
                    one + two.replace("log ", "log stream-finished-2\nlog ")]:
            with self.assertRaises(AssertionError):
                stream["timings"](bad, 2)


if __name__ == "__main__":
    unittest.main()
