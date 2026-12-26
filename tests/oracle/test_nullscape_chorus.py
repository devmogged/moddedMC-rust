"""Synthetic controls for the narrow chorus-order diagnostic; no server or ZIP."""
from itertools import product
from types import SimpleNamespace
import unittest
from unittest import mock

import nullscape_chorus as seam


class ChorusSeam(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.flat = {(x, z): 45 for x, z in product(range(1984, 2000), range(-304, -272))}
        cls.trace, cls.north = seam.simulate(cls.flat, (seam.NORTH, seam.SOUTH))
        reverse, cls.south = seam.simulate(cls.flat, (seam.SOUTH, seam.NORTH))
        if cls.trace != reverse:
            raise AssertionError("reversing the order must not move the roots")
        for blocks in (cls.north, cls.south):
            blocks[cls.trace["occupied"][1]] = (seam.PLANT, ())

    def test_same_draw_different_site_if_previous_plant_is_ignored(self):
        occupied = (1984, 45, -279)
        self.assertEqual(self.trace["occupied"], (40, occupied, 5833))
        self.assertEqual(seam.attempts(seam.VARIATION, 1984, -279), 15)
        i, pos, rng = next(seam.placements(seam.SOUTH, seam.VARIATION, self.flat, set()))
        self.assertEqual((i, pos, rng.draws - 1), (10, (1999, 45, -280), 629))
        self.assertEqual(self.trace["south"], (11, (1988, 45, -287), 629))
        self.assertEqual(self.trace["north"], (8, (1984, 45, -289), 1665))

    def test_order_alone_changes_the_full_border_and_partial_neighbors(self):
        _, orders, size, changes = seam.explain(self.flat, self.north, self.south)
        self.assertEqual((orders, size), (("north-first", "south-first"), 81))
        self.assertEqual(len(changes), 34)
        border = {p for p in changes if (p[0] // 16, p[2] // 16) == seam.BORDER}
        self.assertEqual(border, {(1983, y, -288) for y in range(58, 62)})
        self.assertEqual(self.north[1983, 61, -288], (seam.FLOWER, (("age", "5"),)))
        self.assertTrue(border.isdisjoint(self.south))
        self.assertFalse(seam.explain(self.flat, self.south, self.south)[-1])

    def test_unmodeled_changes_report_their_chunk_without_claiming_parity(self):
        data = dict(self.north)
        for pos in [(1982, 76, -288), (1982, 77, -288), (1990, 78, -296)]:
            data[pos] = (seam.PLANT, ())
        with self.assertRaises(ValueError) as failure:
            seam.explain(self.flat, data, self.south)
        message = str(failure.exception)
        self.assertIn("native north-first, Java south-first on 81 modeled positions only", message)
        self.assertIn("3 additional chorus differences", message)
        self.assertIn("first (1982, 76, -288)", message)
        self.assertIn("counts by chunk: (123, -18): 2, (124, -19): 1", message)
        self.assertIn("First extra rarity-hit candidates", message)
        self.assertIn("(attempt, position, draw; not grown)", message)
        self.assertIn("north-first [north quadratic:", message)
        self.assertIn("south-first [north quadratic:", message)

    def test_tail_audit_does_not_grow_candidates_or_change_modeled_roots(self):
        roots = [(1, (1, 45, 0), SimpleNamespace(draws=10)),
                 (2, (2, 45, 0), SimpleNamespace(draws=20)),
                 (3, (3, 45, 0), SimpleNamespace(draws=30)),
                 (4, (4, 45, 0), SimpleNamespace(draws=40))]
        for audit in (False, True):
            stream = iter(roots)
            traces = {}
            with mock.patch.object(seam, "grow") as grow:
                extra = seam.grow_selected({}, stream, ("a", "b"), traces, audit_tail=audit)
            self.assertEqual(traces, {"a": (1, (1, 45, 0), 9), "b": (2, (2, 45, 0), 19)})
            self.assertEqual([call.args[1] for call in grow.call_args_list], [r[1] for r in roots[:2]])
            self.assertEqual(extra, (3, (3, 45, 0), 29) if audit else None)
            self.assertEqual(next(stream), roots[3 if audit else 2])

        with mock.patch.object(seam, "grow"):
            self.assertIsNone(seam.grow_selected({}, iter(roots[:2]), ("a", "b"), {}, audit_tail=True))

    def test_tail_inspection_preserves_the_real_synthetic_model(self):
        for order, expected in (((seam.NORTH, seam.SOUTH), self.north),
                                ((seam.SOUTH, seam.NORTH), self.south)):
            extra = {}
            trace, model = seam.simulate(self.flat, order, extra_candidates=extra)
            model[trace["occupied"][1]] = (seam.PLANT, ())
            self.assertEqual(trace, self.trace)
            self.assertEqual(model, expected)
            self.assertEqual(set(extra), {seam.NORTH, seam.SOUTH})

    def test_connections_are_not_symmetrized_after_growth(self):
        for model in (self.north, self.south):
            self.assertEqual(dict(model[1984, 45, -289][1])["east"], "false")
            self.assertEqual(dict(model[1985, 45, -289][1])["west"], "true")

    def test_wrong_property_missing_plant_and_unexplained_delta_fail_closed(self):
        missing = dict(self.north)
        del missing[self.trace["occupied"][1]]
        bad_face = {**self.north, (1983, 58, -288): (seam.PLANT, ())}
        extra = {**self.north, (1982, 77, -288): (seam.PLANT, ())}
        for data in (missing, bad_face, extra):
            with self.assertRaises(ValueError):
                seam.explain(self.flat, data, self.south)


if __name__ == "__main__":
    unittest.main()
