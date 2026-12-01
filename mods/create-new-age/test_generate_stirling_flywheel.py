"""Regression tests for the miniature wheel's release-derived geometry."""
import json
from pathlib import Path
import unittest

from generate_stirling_flywheel import flat_strips


class StirlingFlywheelTest(unittest.TestCase):
    def test_triangle_and_winding(self):
        points = [(5, 6, 15), (8, 6, 8), (11, 6, 15)]
        uv = [(13, 0), (14.5, 3.5), (16, 0)]
        forward = flat_strips(points, uv)
        reverse = flat_strips(points[::-1], uv[::-1])
        self.assertEqual(len(forward), 4)
        self.assertEqual(len(reverse), 4)
        self.assertTrue(all(set(e['faces']) == {'down'} for e in forward))
        self.assertTrue(all(set(e['faces']) == {'up'} for e in reverse))
        self.assertEqual(forward[0]['from'][2], 8)
        self.assertEqual(forward[-1]['to'][2], 15)
        self.assertLess(forward[0]['to'][0] - forward[0]['from'][0],
                        forward[-1]['to'][0] - forward[-1]['from'][0])

    def test_tapered_rim_strips_preserve_uv_band(self):
        points = [(-1.1, 11, 29.969344), (17.1, 11, 29.969344),
                  (15.041632, 11, 25), (0.958368, 11, 25)]
        uv = [(0, 3), (9, 3), (8, 5.5), (1, 5.5)]
        strips = flat_strips(points, uv)
        self.assertEqual(len(strips), 4)
        self.assertTrue(all(set(e['faces']) == {'up'} for e in strips))
        self.assertEqual(strips[0]['from'][2], 25)
        self.assertEqual(strips[-1]['to'][2], 29.969344)
        for element in strips:
            coords = element['faces']['up']['uv']
            self.assertTrue(0 <= coords[0] <= 9 and 0 <= coords[2] <= 9)
            self.assertTrue(3 <= coords[1] <= 5.5 and 3 <= coords[3] <= 5.5)

    def test_checked_in_geometry(self):
        path = Path(__file__).parent / 'resources/assets/create_new_age/models/block/stirling_flywheel_native.json'
        model = json.loads(path.read_text())
        self.assertEqual(model['textures']['0'], 'create:block/flywheel')
        elements = model['elements']
        self.assertEqual(len(elements), 260)
        self.assertEqual(sum(len(e['faces']) for e in elements), 260)
        self.assertEqual(min(e['from'][1] for e in elements), 3)
        self.assertEqual(max(e['to'][1] for e in elements), 13)
        for e in elements:
            self.assertTrue(all(-16 <= v <= 32 for v in e['from'] + e['to']))
            self.assertTrue(all(a <= b for a, b in zip(e['from'], e['to'])))
            self.assertIn(e.get('rotation', {}).get('angle', 0), (0, 45, -45, 22.5, -22.5))
            for face in e['faces'].values():
                self.assertEqual(face['texture'], '#0')
                self.assertTrue(all(0 <= v <= 16 for v in face['uv']))


if __name__ == '__main__':
    unittest.main()
