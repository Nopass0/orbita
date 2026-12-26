"""Read the public disposable-disk code only when multiple OCR results agree."""
from pathlib import Path
import runpy
import unittest

confirmed_digits = runpy.run_path(str(Path(__file__).with_name("qemu-setup.py")))["confirmed_digits"]


class SetupReadback(unittest.TestCase):
    def test_antialiased_three_and_five_and_leading_zeroes(self):
        self.assertEqual(confirmed_digits(["5784", "3784", "3784", "5784", "3784", "3784"]), "3784")
        self.assertEqual(confirmed_digits(["", "0123", "123", "0123"]), "0123")

    def test_refuse_ties_one_guess_or_non_ascii(self):
        for votes in ([], ["1111"], ["1111", "1111", "2222", "2222"],
                      ["0000", "1111", "2222", "0000"], ["１２３４", "１２３４"]):
            self.assertIsNone(confirmed_digits(votes))


if __name__ == "__main__":
    unittest.main()
