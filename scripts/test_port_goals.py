"""Exercise native AI imports on compiled synthetic classes without loading them."""

import io
import json
import unittest
import zipfile
from contextlib import redirect_stdout
from types import SimpleNamespace

import port_goals as goals
from port_test_fixture import JavaFixture

ENTITY = goals.ENTITY
AI = goals.AI
SOURCES = {
    ENTITY + "Mob": """import net.minecraft.world.entity.ai.goal.GoalSelector;
        public class Mob {
            public GoalSelector goalSelector, targetSelector;
            protected void registerGoals() {}
        }""",
    ENTITY + "PathfinderMob": "public class PathfinderMob extends Mob {}",
    ENTITY + "player/Player": "public class Player {}",
    AI + "GoalSelector": "public class GoalSelector { public void addGoal(int p, Goal g) {} }",
    AI + "Goal": "public class Goal {}",
    AI + "FloatGoal": """public class FloatGoal extends Goal {
        public FloatGoal(net.minecraft.world.entity.Mob mob) {}
    }""",
    AI + "LookAtPlayerGoal": """public class LookAtPlayerGoal extends Goal {
        public LookAtPlayerGoal(net.minecraft.world.entity.Mob mob, Class<?> target, float distance) {}
    }""",
    AI + "RandomSwimmingGoal": """public class RandomSwimmingGoal extends Goal {
        public RandomSwimmingGoal(net.minecraft.world.entity.PathfinderMob mob, double speed, int interval) {}
    }""",
    AI + "target/HurtByTargetGoal": """public class HurtByTargetGoal extends net.minecraft.world.entity.ai.goal.Goal {
        public HurtByTargetGoal(net.minecraft.world.entity.PathfinderMob mob, Class<?>... ignored) {}
        public HurtByTargetGoal setAlertOthers(Class<?>... excluded) { return this; }
    }""",
    "demo/RiverFishEntity": """
        import net.minecraft.world.entity.*;
        import net.minecraft.world.entity.player.Player;
        import net.minecraft.world.entity.ai.goal.*;
        import net.minecraft.world.entity.ai.goal.target.HurtByTargetGoal;
        class RiverFishEntity extends PathfinderMob {
            static { if (true) throw new AssertionError(); }
            protected void registerGoals() {
                super.registerGoals();
                goalSelector.addGoal(1, new RandomSwimmingGoal(this, 1.25, 43));
                goalSelector.addGoal(3, new LookAtPlayerGoal(this, Player.class, 6.0f));
                targetSelector.addGoal(2, new HurtByTargetGoal(this).setAlertOthers());
                goalSelector.addGoal(4, new FloatGoal(this) {});
            }
        }
        class Guarded extends PathfinderMob {
            static boolean enabled;
            protected void registerGoals() { if (enabled) goalSelector.addGoal(1, new FloatGoal(this)); }
        }
        class Other extends PathfinderMob {
            int priority;
            protected void registerGoals() {
                targetSelector.addGoal(1, new FloatGoal(this));
                goalSelector.addGoal(priority, new FloatGoal(this));
                goalSelector.addGoal(1, new LookAtPlayerGoal(this, PathfinderMob.class, 5f));
                targetSelector.addGoal(3, new HurtByTargetGoal(this, Player.class));
            }
        }""",
}


class GoalTest(JavaFixture):
    def test_typed_goals_and_reviewed_regeneration(self):
        self.compile_fixture(SOURCES)
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in self.root.joinpath("demo").glob("*.class"):
                archive.write(path, "demo/" + path.name)
            archive.writestr("assets/demo/lang/en_us.json", '{"entity.demo.river_fish":"Fish"}')
        _, classes, names = goals.extract(jar)
        self.assertFalse(any("sdk" in row for row in classes["demo/Other"]))
        self.assertIn("conditional", classes["demo/Guarded"][0]["review"])
        rows = classes["demo/RiverFishEntity"]
        self.assertIn("superclass", rows[0]["review"])
        self.assertEqual(rows[1]["sdk"], {"speed": 1.25, "swimming": 43})
        self.assertEqual(rows[2]["sdk"], {"native": "LookAt", "target": "minecraft:player", "range": 6.0})
        self.assertEqual(rows[3]["sdk"], {"native": "Revenge", "alert_others": True})
        self.assertIn("review", rows[4])
        self.assertEqual(goals.suggestions(classes, names | {"other:river_fish"}), {})
        draft = goals.suggestions(classes, names)
        rule = draft["demo:river_fish"]
        self.assertEqual(rule["goals"], ["RandomSwimmingGoal", "LookAtPlayerGoal", "target/HurtByTargetGoal"])
        policy = self.root / "rules.json"
        policy.write_text(json.dumps(draft))
        (self.root / "Cargo.toml").touch()
        args = SimpleNamespace(jar=jar, goals=policy, port=self.root, json=False, against=None, write=True, check=False)
        report = goals.batch([dict(port="test", jar=str(jar), against=str(jar))])
        self.assertEqual(report["supported"].total(), 3)
        self.assertEqual(report["releases"][0]["changes"]["changed"], [])
        with redirect_stdout(io.StringIO()):
            goals.run(args)
        out = self.root / "src/release_goals.rs"
        rust = out.read_text()
        self.assertIn("ai.add_random_swimming(registry, kind, 1, 1.25, 43)?", rust)
        self.assertIn("goals.add(registry, kind, 2, NativeGoal::Revenge { alert_others: true })?", rust)
        out.write_text("// local change")
        args.against = jar
        with self.assertRaisesRegex(ValueError, "edited"), redirect_stdout(io.StringIO()):
            goals.run(args)
        self.assertEqual(out.read_text(), "// local change")
        rule["goals"].reverse()
        with self.assertRaisesRegex(ValueError, "reordered"):
            goals.select(classes, draft)

    def test_timed_targets_preserve_flags_and_reject_predicates(self):
        self.compile_fixture({
            **SOURCES,
            ENTITY + "animal/IronGolem": "public class IronGolem {}",
            AI + "RandomStrollGoal": """public class RandomStrollGoal extends Goal {
                public RandomStrollGoal(net.minecraft.world.entity.PathfinderMob m, double speed, int interval) {}
            }""",
            AI + goals.NEAREST: """
                import net.minecraft.world.entity.Mob;
                import java.util.function.Predicate;
                public class NearestAttackableTargetGoal extends net.minecraft.world.entity.ai.goal.Goal {
                    public NearestAttackableTargetGoal(Mob m, Class<?> c, boolean see) {}
                    public NearestAttackableTargetGoal(Mob m, Class<?> c, boolean see, boolean reach) {}
                    public NearestAttackableTargetGoal(Mob m, Class<?> c, boolean see, Predicate<?> p) {}
                    public NearestAttackableTargetGoal(Mob m, Class<?> c, int n, boolean see, boolean reach, Predicate<?> p) {}
                }""",
            "demo/Hunter": """
                import net.minecraft.world.entity.*;
                import net.minecraft.world.entity.player.Player;
                import net.minecraft.world.entity.animal.IronGolem;
                import net.minecraft.world.entity.ai.goal.*;
                import net.minecraft.world.entity.ai.goal.target.*;
                class Hunter extends PathfinderMob {
                    protected void registerGoals() {
                        goalSelector.addGoal(5, new RandomStrollGoal(this, 0.8, 75));
                        targetSelector.addGoal(1, new NearestAttackableTargetGoal(this, Player.class, true));
                        targetSelector.addGoal(2, new NearestAttackableTargetGoal(this, IronGolem.class, false, true));
                        targetSelector.addGoal(2, new NearestAttackableTargetGoal(this, Player.class, 0, false, false, null));
                        targetSelector.addGoal(2, new NearestAttackableTargetGoal(this, Player.class, true, null));
                        targetSelector.addGoal(2, new HurtByTargetGoal(this));
                    }
                }
                class Uncertain extends PathfinderMob {
                    protected void registerGoals() {
                        goalSelector.addGoal(5, new RandomStrollGoal(this, 0.8, 0));
                        targetSelector.addGoal(1, new NearestAttackableTargetGoal(this, Player.class, true, e -> true));
                        targetSelector.addGoal(1, new NearestAttackableTargetGoal(this, Mob.class, true));
                        targetSelector.addGoal(1, new NearestAttackableTargetGoal(this, Player.class, 65536, true, true, null));
                        targetSelector.addGoal(1, new NearestAttackableTargetGoal(this, Player.class, true));
                    }
                }""",
        })
        jar = self.root / "hunters.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for name in ("Hunter", "Uncertain"):
                archive.write(self.root / f"demo/{name}.class", f"demo/{name}.class")
        _, classes, _ = goals.extract(jar)
        rows = classes["demo/Hunter"]
        self.assertEqual(rows[1]["sdk"], dict(nearest="minecraft:player", check_interval=10,
                                              check_visibility=True, check_can_navigate=False))
        self.assertEqual(rows[2]["sdk"], dict(nearest="minecraft:iron_golem", check_interval=10,
                                              check_visibility=False, check_can_navigate=True))
        self.assertEqual(rows[3]["sdk"]["check_interval"], 0)
        self.assertEqual(rows[4]["sdk"], rows[1]["sdk"])
        self.assertEqual(["sdk" in row for row in classes["demo/Uncertain"]], [False] * 4 + [True])
        policy = goals.suggestions(classes, {"demo:hunter", "demo:uncertain"})
        self.assertEqual(list(policy), ["demo:hunter"])
        rust = goals.module(goals.select(classes, policy)).decode()
        self.assertIn("timed.add_stroll(registry, kind, 5, 0.8, 75)?;", rust)
        self.assertIn('NearestTarget { target: "minecraft:iron_golem", check_interval: 10, '
                      'check_visibility: false, check_can_navigate: true }', rust)
        self.assertEqual(rust.count("timed.add_target("), 4)
        self.assertNotIn("NativeGoal::Swim", rust)

    def test_custom_scheduling_requires_a_reviewed_class(self):
        self.compile_fixture({
            **SOURCES,
            AI + "Goal": """public class Goal {
                public enum Flag { MOVE, LOOK, TARGET }
                protected void setFlags(java.util.EnumSet<Flag> flags) {}
                public boolean requiresUpdateEveryTick() { return false; }
            }""",
            "demo/Squid": """
                import net.minecraft.world.entity.PathfinderMob;
                import net.minecraft.world.entity.ai.goal.*;
                import java.util.EnumSet;
                class Squid extends PathfinderMob {
                    protected void registerGoals() {
                        goalSelector.addGoal(3, new Hide());
                        goalSelector.addGoal(4, new Search(this));
                        goalSelector.addGoal(5, new Dynamic());
                        goalSelector.addGoal(6, new WithRange(3));
                        goalSelector.addGoal(7, new FloatGoal(this));
                        goalSelector.addGoal(8, new WrongSelector());
                        goalSelector.addGoal(9, new Toggle());
                    }
                    class Hide extends Goal {
                        int ticks = 0;
                        Hide() { setFlags(EnumSet.of(Flag.MOVE, Flag.LOOK)); }
                    }
                    class Search extends Goal {
                        Search(Squid self) { setFlags(EnumSet.of(Flag.LOOK)); }
                        public boolean requiresUpdateEveryTick() { return true; }
                    }
                    class Dynamic extends Goal {
                        void start() { setFlags(EnumSet.of(Flag.MOVE)); }
                    }
                    class WithRange extends Goal {
                        WithRange(int range) { setFlags(EnumSet.of(Flag.LOOK)); }
                    }
                    class WrongSelector extends Goal {
                        WrongSelector() { setFlags(EnumSet.of(Flag.TARGET)); }
                    }
                    class Toggle extends Goal {
                        boolean running;
                        public boolean requiresUpdateEveryTick() { return running; }
                    }
                }""",
        })
        jar = self.root / "squid.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("Squid*.class"):
                archive.write(path, "demo/" + path.name)
        release, classes, _ = goals.extract(jar)
        rows = classes["demo/Squid"]
        self.assertEqual([i for i, r in enumerate(rows) if "binding" in r], [0, 1])
        self.assertEqual(rows[0]["binding"]["controls"], ["MOVE", "LOOK", "REDUCED_TICK"])
        self.assertEqual(rows[1]["binding"]["controls"], ["LOOK"])
        self.assertEqual(goals.suggestions(classes, {"demo:squid"})["demo:squid"]["goals"], ["FloatGoal"])
        bindings = [dict(bind=r["constructor"], rust="crate::squid::" + r["constructor"].split("$")[1],
                         sha256=release.hashes["class", r["constructor"] + ".class"]) for r in rows[:2]]
        policy = {"demo:squid": {"class": "demo.Squid", "goals": [*bindings, "FloatGoal"]}}
        rust = goals.module(goals.select(classes, policy)).decode()
        self.assertIn("stateful.add::<crate::squid::Hide>", rust)
        self.assertIn("priority: 3, controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK", rust)
        self.assertIn("priority: 4, controls: goal_control::LOOK }", rust)
        rows[4]["priority"] = 4
        with self.assertRaisesRegex(ValueError, "selector order"):
            goals.select(classes, policy)
        rows[4]["priority"] = 7
        bindings[0]["sha256"] = "a" * 64
        with self.assertRaisesRegex(ValueError, "changed custom goal"):
            goals.select(classes, policy)
        self.assertEqual(goals.module(goals.select(classes, policy, baseline=True)).decode(), rust)
        bindings[0]["rust"] = "crate::Type>(); run::<Type"
        with self.assertRaisesRegex(ValueError, "invalid custom"):
            goals.select(classes, policy)

    def test_equal_priority_order_across_host_phases(self):
        rows = [{"constructor": AI + "PanicGoal", "priority": 5, "selector": "goals",
                 "sdk": {"navigation": "ESCAPE_DANGER", "speed": 1.0}},
                {"constructor": AI + "FloatGoal", "priority": 5, "selector": "goals", "sdk": {"native": "Swim"}}]
        rule = {"class": "demo.Frog", "goals": ["PanicGoal", "FloatGoal"]}
        with self.assertRaisesRegex(ValueError, "selector order"):
            goals.select({"demo/Frog": rows}, {"demo:frog": rule})


if __name__ == "__main__":
    unittest.main()