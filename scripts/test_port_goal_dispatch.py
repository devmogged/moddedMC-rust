"""Exercise direct interface decisions from compiled, unexecuted releases."""

import json
import zipfile

import port_goal_bindings as bindings
import port_goal_checks
import port_goals
from port_test_fixture import JavaFixture
from test_port_goals import SOURCES


class DispatchTest(JavaFixture):
    def test_two_species_share_one_goal_and_keep_distinct_decisions(self):
        self.compile_fixture({**SOURCES, "demo/Habitat": """
            import net.minecraft.world.entity.PathfinderMob;
            import net.minecraft.world.entity.ai.goal.Goal;
            interface Habitat {
                boolean allowed();
                int distance();
                default boolean guard() { return true; }
            }
            class Search extends Goal {
                Habitat actor;
                Search(PathfinderMob m) { actor = (Habitat) m; }
                boolean start() { return actor.allowed() && actor.distance() > 0; }
                boolean keep() { return actor.allowed(); }
            }
            class Bird extends PathfinderMob implements Habitat {
                protected void registerGoals() { goalSelector.addGoal(1, new Search(this)); }
                public boolean allowed() { return true; }
                public boolean allowed(int i) { return i > 0; }
                public int distance() { return 5; }
            }
            class Crab extends PathfinderMob implements Habitat {
                int timer;
                protected void registerGoals() { goalSelector.addGoal(2, new Search(this)); }
                public boolean allowed() { return timer > 0; }
                public int distance() { return 10; }
            }
            class Changed extends PathfinderMob implements Habitat {
                protected void registerGoals() { goalSelector.addGoal(2, new Search(this)); }
                public synchronized boolean allowed() { return false; }
                public int distance() { try { return 5; } catch (RuntimeException e) { return 5; } }
            }
            class Inherited extends Bird {
                protected void registerGoals() { goalSelector.addGoal(1, new Search(this)); }
            }
        """})
        jar = self.root / "birds.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("*.class"):
                archive.write(path, "demo/" + path.name)
        _, classes, _, _ = port_goals.extract(jar)
        owners = {"demo/Bird": {"test:bird"}, "demo/Crab": {"test:crab"}}
        policy = {key: {"class": name, "goals": []} for name, ids in owners.items() for key in ids}
        proposal, = bindings.drafts(classes, owners)
        allowed, distance = "demo/Habitat.allowed()Z", "demo/Habitat.distance()I"
        spec = dict(proposal["draft"], rust="crate::Search", controls=["MOVE"])
        self.assertEqual(spec["dispatch"], [dict(call=allowed), dict(call=distance, range=[5, 10])])
        first, second = proposal["calls"]
        self.assertEqual(first["dispatch"][allowed], dict(value=True, callers=["keep()Z", "start()Z"]))
        self.assertNotIn("value", second["dispatch"][allowed])
        self.assertNotIn("dispatch", classes["demo/Inherited"][0])
        for evidence in classes["demo/Changed"][0]["dispatch"].values():
            self.assertNotIn("value", evidence)

        def select():
            path = self.root / "goal-adapters.json"
            path.write_text(json.dumps([spec]))
            return port_goals.select(classes, policy, adapters=bindings.adapters(path, policy))

        with self.assertRaisesRegex(ValueError, "test:crab.*requires a reviewed"):
            select()
        binding = dict(rust="crate::crab::allowed", sha256=second["dispatch"][allowed]["sha256"])
        spec["dispatch"][0]["callbacks"] = {"test:crab": binding}
        code = port_goals.module(select()).decode()
        self.assertIn('"test:bird" => Some((|_, _| true, 5))', code)
        self.assertIn('"test:crab" => Some((crate::crab::allowed, 10))', code)
        spec["check"] = {"test:crab": "seek-water"}
        checks = list(port_goal_checks.adapter_checks(policy, select()))
        self.assertIn("# @case test:crab seek-water check", checks)
        self.assertNotIn("test:bird", "\n".join(checks))
        spec["check"]["test:unselected"] = "leave-water"
        with self.assertRaisesRegex(ValueError, "must target a selected species"):
            select()
        del spec["check"]
        binding["sha256"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "changed implementation"):
            select()
        binding["sha256"] = second["dispatch"][allowed]["sha256"]
        spec["dispatch"][1]["range"] = [5, 8]
        with self.assertRaisesRegex(ValueError, "outside reviewed bounds"):
            select()
        spec["dispatch"].pop()
        with self.assertRaisesRegex(ValueError, "unbound goal decision"):
            select()
