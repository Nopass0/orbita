"""An empty layout, window frame or previous article cannot pass as paint."""
from pathlib import Path
import runpy
import unittest

bench = runpy.run_path(str(Path(__file__).with_name("qemu-browser-paint.py")))


class PaintTest(unittest.TestCase):
    def test_requires_ink_and_background_in_the_same_block(self):
        w, h = 400, 180
        bg = bytes.fromhex(bench["PAPER"][0])
        white = bytes([255] * 3)
        visible = bench["article_visible"]

        def panel(code, inside):
            bar = white * 110 + bg * 180 + white * 110
            if inside:
                bar = bar[:585] + white * 10 + bar[615:]
            return visible(bar * h, w, h, code)

        self.assertFalse(visible(white * (w * h), w, h, bench["PAPER"][0]))
        self.assertFalse(panel(bench["PAPER"][0], False))
        self.assertFalse(panel(bench["ACTIVE"], True))
        self.assertTrue(panel(bench["PAPER"][0], True))

    def test_each_navigation_gets_a_new_external_script_and_color(self):
        self.assertNotEqual(bench["PAPER"][0], bench["PAPER"][1])
        for i in range(10):
            doc = bench["article"](i)
            self.assertIn(f'src="/details-{i}.js"'.encode(), doc)
            self.assertIn(bench["PAPER"][i % len(bench["PAPER"])].encode(), doc)
            self.assertNotIn(b"/finished", doc)
