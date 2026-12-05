"""Deterministic tests for the released-model conversion (stdlib only)."""
import json
from pathlib import Path
import unittest

from generate_coil_model import close, convert_box, corners, rotate, uv_face


class CoilModelTest(unittest.TestCase):
    def test_rotated_open_box_preserves_geometry_and_uv(self):
        lo, hi = (4, 1.5, -10), (12, 14.5, -4)
        faces = ['north', 'east', 'south', 'up', 'down']
        uv = [(6.5, 0), (6.5, 3.25), (8.5, 3.25), (8.5, 0)]
        # Source ordering may begin at any cyclic vertex.
        source = [([rotate(p, 45) for p in corners(lo, hi, name)[1:] + corners(lo, hi, name)[:1]], uv[1:] + uv[:1]) for name in faces]
        result = convert_box(source)
        self.assertTrue(close(result['from'], lo))
        self.assertTrue(close(result['to'], hi))
        self.assertEqual(result['rotation']['angle'], 45)
        self.assertEqual(set(result['faces']), set(faces))
        for face in result['faces'].values():
            self.assertEqual(face['uv'], [6.5, 0, 8.5, 3.25])
            self.assertNotIn('rotation', face)

    def test_uv_assignment_preserves_rotated_and_mirrored_corners(self):
        for uv in ([(1, 3), (1, 2), (4, 2), (4, 3)], [(4, 3), (1, 3), (1, 2), (4, 2)]):
            face = uv_face(uv)
            u0, v0, u1, v1 = face['uv']
            order = [(u0, v0), (u0, v1), (u1, v1), (u1, v0)]
            shift = face.get('rotation', 0) // 90
            self.assertEqual(uv, [order[(i+shift) % 4] for i in range(4)])

    def test_checked_in_release_conversion(self):
        path = Path(__file__).parent / 'resources/assets/create_new_age/models/block/generator_coil/native.json'
        model = json.loads(path.read_text())
        elements = model['elements']
        self.assertEqual(len(elements), 190)
        self.assertEqual(sum(len(e['faces']) for e in elements), 444)
        self.assertEqual(len(elements[-46:]), 46)
        self.assertEqual(sum(len(e['faces']) for e in elements[-46:]), 236)
        self.assertEqual(elements[-6]['from'], [6, 0, 6])
        self.assertEqual(elements[-6]['to'], [10, 16, 10])
        for e in elements:
            self.assertTrue(all(-16 <= v <= 32 for v in e['from'] + e['to']))
            self.assertTrue(all(a <= b for a, b in zip(e['from'], e['to'])))
            self.assertIn(e.get('rotation', {}).get('angle', 0), (0, 45, -45))
            for face in e['faces'].values():
                self.assertEqual(face['texture'], '#0')
                self.assertTrue(all(0 <= v <= 16 for v in face['uv']))


if __name__ == '__main__':
    unittest.main()
