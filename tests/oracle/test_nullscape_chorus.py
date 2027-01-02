"""Synthetic controls for the narrow chorus-order diagnostic; no server or ZIP."""
import io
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
        data, reference = dict(self.north), dict(self.south)
        for pos in [(1982, 76, -288), (1982, 77, -288)]:
            data[pos] = (seam.PLANT, ())
        changed_face = (1990, 78, -296)
        data[changed_face] = (seam.PLANT, (("up", "true"),))
        reference[changed_face] = (seam.PLANT, (("up", "false"),))
        stages = ({seam.NORTH: "minecraft:spawn", seam.SOUTH: "minecraft:spawn", seam.BORDER: "minecraft:full"},
                  {chunk: "minecraft:full" for chunk in (seam.NORTH, seam.SOUTH, seam.BORDER)})
        with self.assertRaises(ValueError) as failure:
            seam.explain(self.flat, data, reference, stages=stages)
        message = str(failure.exception)
        self.assertIn("native north-first, Java south-first on 81 modeled positions only", message)
        self.assertIn("3 additional chorus differences", message)
        self.assertIn("first (1982, 76, -288)", message)
        self.assertIn("counts by chunk: (123, -18): 2, (124, -19): 1", message)
        self.assertIn("First extra rarity-hit candidates", message)
        self.assertIn("(attempt, position, draw; not grown)", message)
        self.assertIn("north-first [north quadratic:", message)
        self.assertIn("south-first [north quadratic:", message)
        self.assertIn("Saved mismatch witnesses (first lexicographic coordinate per chunk; not a scheduler trace)", message)
        # The modeled differences must remain separately visible even when
        # the extra differences prevent the normal stage-count summary.
        self.assertIn("modeled [(123, -18): 4, first (1983, 58, -288), "
                      f"native [minecraft:full {self.north[1983, 58, -288]!r}], "
                      "Java [minecraft:full not a chorus block]", message)
        self.assertIn("unmodeled [(123, -18): 2, first (1982, 76, -288), "
                      "native [minecraft:full ('minecraft:chorus_plant', ())], "
                      "Java [minecraft:full not a chorus block]; "
                      "(124, -19): 1, first (1990, 78, -296), "
                      "native [minecraft:spawn ('minecraft:chorus_plant', (('up', 'true'),))], "
                      "Java [minecraft:full ('minecraft:chorus_plant', (('up', 'false'),))]", message)

    def test_mismatch_summary_is_order_independent_and_does_not_infer_missing_states(self):
        positions = [(1982, 76, -288), (1981, 77, -288), (1990, 78, -296)]
        native = {positions[0]: (seam.PLANT, ()), positions[2]: (seam.PLANT, ())}
        reference = {positions[1]: (seam.FLOWER, (("age", "5"),))}
        summary = seam.mismatch_summary(positions, native, reference)
        self.assertEqual(summary, seam.mismatch_summary(reversed(positions), native, reference))
        self.assertIn("first (1981, 77, -288), native [saved stage unavailable not a chorus block], "
                      "Java [saved stage unavailable ('minecraft:chorus_flower', (('age', '5'),))]", summary)
        self.assertEqual(seam.mismatch_summary([], native, reference), "none")

    def test_check_passes_saved_stages_to_the_modeled_only_failure_receipt(self):
        stages = {seam.NORTH: "minecraft:spawn", seam.SOUTH: "minecraft:spawn", seam.BORDER: "minecraft:full"}
        java_stages = {chunk: "minecraft:full" for chunk in stages}
        captures = [(self.flat, self.north, stages), (self.flat, self.south, java_stages)]
        # Use only our synthetic captures, not any saved world or original pack.
        with (mock.patch.object(seam.saved, "check_matching_worlds"),
              mock.patch.object(seam.terrain, "pinned_pack"),
              mock.patch.object(seam.terrain, "read_run"),
              mock.patch.object(seam.terrain, "compare"),
              mock.patch.object(seam.saved, "check_jar"),
              mock.patch.object(seam, "snapshot", side_effect=captures),
              mock.patch("sys.stdout", new_callable=io.StringIO) as output,
              self.assertRaisesRegex(ValueError, "chorus seam differs")):
            seam.check("synthetic-native", "synthetic-java")
        receipt = output.getvalue()
        self.assertIn("Saved mismatch witnesses (first lexicographic coordinate per chunk; not a scheduler trace)", receipt)
        self.assertIn("(123, -18): 4, first (1983, 58, -288), native [minecraft:full", receipt)
        self.assertIn("native [minecraft:spawn", receipt)
        self.assertIn("Java [minecraft:full", receipt)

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
