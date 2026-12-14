"""Compare independent native measurements with release declarations."""

import unittest

import port_mob_probe as probe


def species(name, **extra):
    return dict(id="demo:" + name, factory="demo/Bird", eggs=[["demo:" + name + "_egg", "common"]],
                expected={"width": 0.4, "height": 1.0, "minecraft:max_health": 12.0}, **extra)


class MeasurementTest(unittest.TestCase):
    def test_reply_order_geometry_overrides_and_unavailable_attributes(self):
        rows = [species("one", default_eyes=0.85), species("two", geometry_methods=["demo/Bird.getDimensions"]),
                species("three", geometry_methods=["demo/Bird.getDimensions"]), species("four")]
        rows[0]["expected"]["eyes"] = 0.85
        probe.apply_results("""  ok: port_mobs 0 minecraft:parrot 0.400000006 1 0.85000002 12
  ok: port_mobs 1 minecraft:chicken 0.4 0.75 0.6 12
  ok: port_mobs 2 minecraft:parrot 0.4 0.7 0.6 -
  ok: port_mobs 3 missing
""", rows)
        self.assertEqual([r["status"] for r in rows], ["matches", "review geometry", "differs", "missing spawn"])
        self.assertEqual(rows[2]["differences"], ["height", "minecraft:max_health"])
        self.assertIsNone(rows[2]["observed"]["minecraft:max_health"])
        drafts = probe.proposals([dict(package="birds", checks=rows)])
        self.assertEqual(drafts["birds"]["entity"], {"demo:one": {
            "class": "demo/Bird", "carrier": "minecraft:parrot", "egg": "demo:one_egg"}})

    def test_drafts_do_not_copy_invalid_eyes_or_pick_an_ambiguous_egg(self):
        rows = [species(x) for x in ("noegg", "two", "rare", "wrong", "named", "known")]
        rows[0]["eggs"].clear()
        rows[1]["eggs"].append(["demo:other", "common"])
        rows[2]["eggs"][0][1] = "epic"
        rows[2]["expected"]["eyes"] = 0.8
        rows[4]["expected"]["eyes"] = 0.7
        rows[5]["default_eyes"] = rows[5]["expected"]["eyes"] = 0.85
        rows[5]["goal"] = {"class": "demo/Bird", "goals": ["FloatGoal"]}
        probe.apply_results("".join(f"  ok: port_mobs {i} minecraft:chicken 0.4 2 1.4 12\n"
                                    for i in range(len(rows))), rows)
        draft = probe.proposals([dict(package="birds", checks=rows)])["birds"]
        self.assertEqual(set(draft["entity"]), {"demo:named", "demo:known"})
        self.assertNotIn("eyes", draft["entity"]["demo:named"])
        self.assertNotIn("eyes", draft["entity"]["demo:known"])
        self.assertEqual(set(draft["registration"]), {"demo:named", "demo:known", "demo:rare"})
        self.assertNotIn("egg", draft["registration"]["demo:rare"])
        self.assertEqual(draft["goal"]["demo:known"]["carrier"], "minecraft:chicken")

    def test_reject_incomplete_misaligned_and_invalid_replies(self):
        okay = "  ok: port_mobs 0 minecraft:parrot 0.4 1 0.85 12\n"
        for reply in ("", okay + okay, okay.replace("mobs 0", "mobs 1"), okay.replace("minecraft:", "demo:"),
                      okay.replace("0.4", "-"), okay.replace("0.85", "0"), okay.replace("12", "nan"),
                      okay.replace(" 12", "")):
            with self.subTest(reply=reply), self.assertRaises(ValueError):
                probe.apply_results(reply, [species("one")])
