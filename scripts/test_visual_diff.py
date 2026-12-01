import math
import runpy
import unittest
from pathlib import Path


make_overlay = runpy.run_path(str(Path(__file__).with_name("visual-diff.py")))["make_overlay"]
PINK = bytes((255, 73, 167, 255))
BLUE = bytes((107, 220, 255, 70))
TRANSPARENT = bytes(4)


class VisualDiffTest(unittest.TestCase):
    def test_strict_euclidean_rgb_threshold(self):
        black = bytes(9)
        # Distances 5, sqrt(26), and 4: only the middle pixel exceeds 5.
        changed, overlay = make_overlay(black, bytes((0, 3, 4, 1, 3, 4, 4, 0, 0)), 3, 1, 5)
        self.assertEqual(changed, 1)
        self.assertEqual(overlay, BLUE + PINK + BLUE)

    def test_fractional_threshold_equality(self):
        changed, overlay = make_overlay(bytes(3), bytes((1, 1, 0)), 1, 1, math.sqrt(2))
        self.assertEqual(changed, 0)
        self.assertEqual(overlay, TRANSPARENT)

    def test_exact_radius_colors_and_clipping(self):
        width, height = 37, 25
        centers = {(0, 0), (1, 0), (9, 0), (13, 12), (width - 1, height - 1)}
        black = bytes(width * height * 3)
        after = bytearray(black)
        for x, y in centers:
            after[3 * (y * width + x)] = 1
        changed, overlay = make_overlay(black, after, width, height, 0)
        self.assertEqual(changed, len(centers))
        for y in range(height):
            for x in range(width):
                if (x, y) in centers:
                    expected = PINK
                elif any((x - cx)**2 + (y - cy)**2 <= 100 for cx, cy in centers):
                    expected = BLUE
                else:
                    expected = TRANSPARENT
                offset = 4 * (y * width + x)
                self.assertEqual(overlay[offset:offset + 4], expected, (x, y))

    def test_identical_images_are_fully_transparent(self):
        pixels = bytes(range(18))
        changed, overlay = make_overlay(pixels, pixels, 3, 2, 0)
        self.assertEqual(changed, 0)
        self.assertEqual(overlay, TRANSPARENT * 6)


if __name__ == "__main__":
    unittest.main()
