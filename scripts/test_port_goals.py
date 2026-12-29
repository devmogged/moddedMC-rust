"""Exercise native AI imports on compiled synthetic classes without loading them."""

import io
import json
import unittest
import zipfile
from collections import defaultdict
from contextlib import redirect_stdout
from types import SimpleNamespace

import port_checks
import port_goal_bindings
import port_goal_checks
import port_goals as goals
import port_plan
import port_targets
from port_classfile import IndexedReleaseHashes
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


class DirectGoalShadowTest(unittest.TestCase):
    def test_numeric_registration_owner_shadow_withholds_all_base_bindings(self):
        def rows(owner, helper):
            def use(goal, priority, descriptor):
                return [("ALOAD_0",), ("GETFIELD", owner, "goalSelector", f"L{goals.SELECTOR};"),
                        ("INT", str(priority)), ("NEW", goal), ("DUP",), ("ALOAD_0",),
                        ("INVOKESPECIAL", goal, "<init>", descriptor),
                        ("INVOKEVIRTUAL", goals.SELECTOR, "addGoal", f"(IL{goals.AI}Goal;)V")]

            navigation = goals.NAVIGATOR + "WaterBoundPathNavigation"
            return {
                (owner, "registerGoals", "()V"): [
                    *use(goals.AI + "FloatGoal", 1, f"({goals.MOB})V"),
                    *use(helper, 2, f"(L{owner};)V"), ("ALOAD_0",),
                    ("INVOKESPECIAL", goals.ENTITY + "PathfinderMob", "registerGoals", "()V"),
                    ("RETURN",)],
                (owner, "createNavigation",
                 f"(Lnet/minecraft/world/level/Level;)L{goals.NAVIGATOR}PathNavigation;"): [
                    ("NEW", navigation), ("DUP",), ("ALOAD_0",), ("ALOAD_1",),
                    ("INVOKESPECIAL", navigation, "<init>",
                     f"({goals.MOB}Lnet/minecraft/world/level/Level;)V"), ("ARETURN",)],
                (owner, "<init>", f"(L{goals.ENTITY}EntityType;Lnet/minecraft/world/level/Level;)V"): [
                    ("ALOAD_0",), ("NEW", goals.SMOOTH), ("DUP",), ("ALOAD_0",),
                    ("INT", "20"), ("INT", "30"), ("FLOAT", "1.0"), ("FLOAT", "0.2"), ("INT", "1"),
                    ("INVOKESPECIAL", goals.SMOOTH, "<init>", f"({goals.MOB}IIFFZ)V"),
                    ("PUTFIELD", owner, "moveControl", f"L{goals.CONTROL}MoveControl;"), ("RETURN",)],
                (helper, "<parent>", goals.AI + "Goal"): [],
                (helper, "<init>", f"(L{owner};)V"): [
                    ("ALOAD_0",), ("INVOKESPECIAL", goals.AI + "Goal", "<init>", "()V"), ("RETURN",)],
            }

        owners = {"demo:finch": "demo/Finch", "demo:other": "demo/Other"}
        methods, hashes = {}, {}
        helpers = {kind: owner + "Goal" for kind, owner in owners.items()}
        for kind, owner in owners.items():
            helper = helpers[kind]
            methods.update(rows(owner, helper))
            hashes["class", owner + ".class"] = "a" * 64
            hashes["class", helper + ".class"] = "b" * 64
        visitor = SimpleNamespace(paths=set(owners.values()))
        entities = {kind: {"class": owner} for kind, owner in owners.items()}

        def analyze(extra=()):
            return goals.goal_classes(visitor, methods, IndexedReleaseHashes(hashes | dict(extra)))

        def direct(kind, *, controls=True):
            rule = {"class": owners[kind], "goals": ["FloatGoal"]}
            if controls:
                rule.update(navigator="WaterBoundPathNavigation", move_control="SmoothSwimmingMoveControl")
            return {kind: rule}

        def custom(kind):
            return {kind: {"class": owners[kind], "goals": [
                dict(bind=helpers[kind], sha256="b" * 64, rust="crate::demo::goal")]}}

        def shared(kind):
            spec = dict(bind=helpers[kind], descriptor=f"(L{owners[kind]};)V",
                        sha256="b" * 64, arguments=[], controls=["REDUCED_TICK"], rust="crate::demo::goal",
                        species=[kind])
            return {kind: {helpers[kind]: spec}}

        def output(classes, controls, kind, route):
            policy = custom(kind) if route == "custom" else direct(kind)
            adapters = shared(kind) if route == "shared" else None
            return goals.module(goals.select(classes, policy, controls, adapters=adapters), policy)

        def plan(classes, controls):
            suggestions = goals.suggestions(classes, set(owners), controls, entities)
            return port_plan.goal_report(dict(classes=classes, controllers=controls,
                                              suggestions=suggestions, entities={"supported": entities}),
                                         "demo", defaultdict(lambda: defaultdict(set)), [])

        original_classes, original_controls = analyze()
        self.assertEqual(original_classes["demo/Finch"][0]["sdk"], {"native": "Swim"})
        self.assertEqual(original_classes["demo/Finch"][1]["binding"]["controls"], ["REDUCED_TICK"])
        self.assertEqual(original_controls["demo/Finch"]["navigator"], "WaterBoundPathNavigation")
        self.assertIn("smooth_swimming", original_controls["demo/Finch"])
        normal = {(kind, route): output(original_classes, original_controls, kind, route)
                  for kind in owners for route in ("direct", "custom", "shared")}
        self.assertIn(b"NativeGoal::Swim", normal["demo:finch", "direct"])
        self.assertIn(b"crate::demo::goal", normal["demo:finch", "custom"])
        self.assertIn(b"crate::demo::goal", normal["demo:finch", "shared"])
        self.assertEqual(plan(original_classes, original_controls)["supported"], 2)

        def extra(path, kind="class"):
            return [((kind, path), "c" * 64)]

        for path, kind in (
            ("META-INF/versions/21/demo/Unrelated.class", "class"),
            ("META-INF/versions/21/demo/Finch$Nested.class", "class"),
            ("META-INF/versions/21x/demo/Finch.class", "class"),
            ("META-INF/versions/21/demo/Finch.class.bak", "class"),
            ("META-INF/versions/21/demo/Finch.class", "other"),
        ):
            with self.subTest(path=path, kind=kind):
                classes, controls = analyze(extra(path, kind))
                self.assertEqual(classes, original_classes)
                self.assertEqual(controls, original_controls)
                for (species, route), rust in normal.items():
                    self.assertEqual(output(classes, controls, species, route), rust)

        for version in ("9", "21", "01", "0"):
            with self.subTest(version=version):
                classes, controls = analyze(extra(f"META-INF/versions/{version}/demo/Finch.class"))
                self.assertEqual(classes["demo/Other"], original_classes["demo/Other"])
                self.assertEqual(controls["demo/Other"], original_controls["demo/Other"])
                for current, previous in zip(classes["demo/Finch"], original_classes["demo/Finch"], strict=True):
                    self.assertEqual(current["versioned_owner"], "demo/Finch")
                    self.assertEqual(current.get("base_evidence", {}),
                                     {key: previous[key] for key in ("sdk", "literal", "binding", "dispatch")
                                      if key in previous})
                    self.assertFalse(set(current) & {"sdk", "literal", "binding", "dispatch"})
                    self.assertIn("versioned shadow", current["review"])
                    if "review" in previous:
                        self.assertTrue(current["review"].startswith(previous["review"] + "; "))
                    restored = {k: v for k, v in current.items()
                                if k not in {"base_evidence", "versioned_owner", "review"}}
                    restored.update(current.get("base_evidence", {}))
                    if "review" in previous:
                        restored["review"] = previous["review"]
                    self.assertEqual(restored, previous)
                self.assertEqual(controls["demo/Finch"]["base_evidence"], original_controls["demo/Finch"])
                self.assertFalse(set(controls["demo/Finch"]) & {"navigator", "smooth_swimming", "navigation_binding"})
                report = plan(classes, controls)
                self.assertEqual(report["supported"], 1)
                self.assertNotIn("demo:finch", report["suggestions"])
                self.assertIn("demo:other", report["suggestions"])
                self.assertTrue(all(use["owner"] != "demo/Finch"
                                    for group in report["families"] for use in group["uses"]))
                for route in ("direct", "custom", "shared"):
                    with self.assertRaisesRegex(ValueError, "demo:finch: review versioned goal registration owner"):
                        output(classes, controls, "demo:finch", route)
                    self.assertEqual(output(classes, controls, "demo:other", route), normal["demo:other", route])
                with self.assertRaisesRegex(ValueError, "review versioned goal registration owner"):
                    goals.select(classes, direct("demo:finch", controls=False))


class GoalTest(JavaFixture):
    def test_stranded_mobs_use_only_the_vanilla_water_tag(self):
        self.compile_fixture({
            **SOURCES,
            "net/minecraft/tags/TagKey": "public class TagKey {}",
            "net/minecraft/tags/FluidTags": "public class FluidTags { public static TagKey WATER, LAVA; }",
            AI + "TryFindWaterGoal": """public class TryFindWaterGoal extends Goal {
                public TryFindWaterGoal(net.minecraft.world.entity.PathfinderMob mob) {}
            }""",
            AI + "TryFindLiquidGoal": """public class TryFindLiquidGoal extends Goal {
                public TryFindLiquidGoal(net.minecraft.world.entity.PathfinderMob mob, net.minecraft.tags.TagKey tag) {}
            }""",
            "demo/Stranded": """
                import net.minecraft.world.entity.PathfinderMob;
                import net.minecraft.world.entity.ai.goal.*;
                import net.minecraft.tags.FluidTags;
                class Stranded extends PathfinderMob {
                    protected void registerGoals() {
                        goalSelector.addGoal(1, new TryFindWaterGoal(this));
                        goalSelector.addGoal(2, new TryFindLiquidGoal(this, FluidTags.WATER));
                        goalSelector.addGoal(3, new TryFindLiquidGoal(this, FluidTags.LAVA));
                    }
                }""",
        })
        jar = self.root / "stranded.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.write(self.root / "demo/Stranded.class", "demo/Stranded.class")
        _, classes, _, _ = goals.extract(jar)
        rows = classes["demo/Stranded"]
        calls = [goals.call(row) for row in rows if "sdk" in row]
        self.assertEqual(calls, [f"goals.add(registry, kind, {p}, NativeGoal::TryFindWater)?;" for p in (1, 2)])
        self.assertIn("review", rows[-1])
        port = self.root / "fish"
        port.mkdir()
        policy = {"demo:fish": {"class": "demo/Stranded",
                                "goals": ["TryFindWaterGoal"]}}
        (port / "goal-rules.json").write_text(json.dumps(policy))
        entry = dict(port=str(port), jar=str(jar))
        report = port_checks.generated([entry], ["demo:fish"], [], "movement")
        movement = report["cases"][0]["movement"]
        script = port_goal_checks.scenario("fish", movement)
        self.assertEqual(script, port_goal_checks.scenario("fish", policy, goals.select(classes, policy)))
        self.assertIn(b"cmd summon demo:fish", script)
        self.assertIn(b"last=1029,149,1031", script)
        self.assertIn(b"moddedmc goals demo:fish", script)
        same = port_checks.generated([dict(entry, against=str(jar))], [], [], "movement")
        self.assertEqual(same["cases"], [])

    def test_only_an_exact_juvenile_guard_can_delegate_to_native_panic(self):
        self.compile_fixture({
            **SOURCES,
            ENTITY + "animal/Animal": """public class Animal extends net.minecraft.world.entity.PathfinderMob {
                public boolean isBaby() { return false; }
            }""",
            AI + "PanicGoal": """public class PanicGoal extends Goal {
                public PanicGoal(net.minecraft.world.entity.PathfinderMob mob, double speed) {}
                public boolean canUse() { return true; }
            }""",
            "demo/Calf": """
                import net.minecraft.world.entity.animal.Animal;
                import net.minecraft.world.entity.ai.goal.PanicGoal;
                class Calf extends Animal {
                    protected void registerGoals() {
                        goalSelector.addGoal(3, new Flee(this, 1.125));
                        goalSelector.addGoal(4, new Adults(this, 1.0));
                        goalSelector.addGoal(5, new Custom(this, 1.0));
                    }
                }
                class Hatchling extends Animal {
                    public boolean isBaby() { return false; }
                    protected void registerGoals() { goalSelector.addGoal(1, new Flee(this, 1.0)); }
                }
                class Flee extends PanicGoal {
                    private final Animal calf;
                    Flee(Animal c, double s) { super(c, s); calf = c; }
                    public boolean canUse() { return calf.isBaby() && super.canUse(); }
                }
                class Adults extends PanicGoal {
                    private final Animal calf;
                    Adults(Animal c, double s) { super(c, s); calf = c; }
                    public boolean canUse() { return !calf.isBaby() && super.canUse(); }
                }
                class Custom extends PanicGoal {
                    private final Animal calf;
                    Custom(Animal c, double s) { super(c, s); calf = c; }
                    public boolean canUse() { return calf.isBaby() && super.canUse(); }
                    public void tick() {}
                }""",
        })
        jar = self.root / "herd.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("*.class"):
                archive.write(path, path.relative_to(self.root).as_posix())
        _, classes, _, _ = goals.extract(jar)
        draft = goals.suggestions(classes, {"herd:calf", "herd:hatchling"})
        self.assertEqual(draft, {"herd:calf": {"class": "demo/Calf", "goals": ["demo/Flee"]}})
        chosen = goals.select(classes, draft)
        generated = goals.module(chosen)
        self.assertIn(b"native_goal_kind::BABY_ESCAPE_DANGER, 3, 1.125", generated)
        check = port_goal_checks.scenario("herd", draft, chosen)
        self.assertIn(b'cmd summon herd:calf 8.5 152 8.5 {Age:-24000,Tags:["calf"]}', check)
        self.assertNotIn(b"herd:hatchling", check)
        draft["herd:calf"]["goals"] = ["demo/Adults"]
        with self.assertRaisesRegex(ValueError, "invalid goal selection"):
            goals.select(classes, draft)

    def test_follow_parent_uses_release_speed_and_tests_an_unrelated_adult_after_reload(self):
        self.compile_fixture({
            **SOURCES,
            ENTITY + "animal/Animal": "public class Animal extends net.minecraft.world.entity.PathfinderMob {}",
            AI + "FollowParentGoal": """public class FollowParentGoal extends Goal {
                public FollowParentGoal(net.minecraft.world.entity.animal.Animal a, double speed) {}
                public FollowParentGoal(net.minecraft.world.entity.Mob m, double speed) {}
            }""",
            "demo/LambEntity": """
                import net.minecraft.world.entity.animal.Animal;
                import net.minecraft.world.entity.ai.goal.FollowParentGoal;
                class LambEntity extends Animal {
                    protected void registerGoals() {
                        goalSelector.addGoal(6, new FollowParentGoal(this, 1.1));
                    }
                }
                class OtherChild extends Animal {
                    double speed;
                    protected void registerGoals() {
                        goalSelector.addGoal(2, new FollowParentGoal(this, speed));
                        goalSelector.addGoal(2, new FollowParentGoal(this, 0));
                        goalSelector.addGoal(2, new FollowParentGoal((net.minecraft.world.entity.Mob)this, 1));
                    }
                }""",
        })
        jar = self.root / "family.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for child in ("LambEntity", "OtherChild"):
                path = f"demo/{child}.class"
                archive.write(self.root / path, path)
        _, classes, _, _ = goals.extract(jar)
        self.assertEqual(len(classes["demo/OtherChild"]), 3)
        self.assertTrue(all("review" in row for row in classes["demo/OtherChild"]))
        policy = goals.suggestions(classes, {"demo:lamb"})
        chosen = goals.select(classes, policy)
        self.assertIn(b"native_goal_kind::FOLLOW_PARENT, 6, 1.1", goals.module(chosen))
        with self.assertRaisesRegex(ValueError, "carrier"):
            port_goal_checks.scenario("demo", policy, chosen)
        policy["demo:lamb"]["carrier"] = "minecraft:sheep"
        script = port_goal_checks.scenario("demo", policy, chosen)
        before, after = script.split(b"stop\nstart")
        self.assertEqual(before.count(b"cmd summon minecraft:sheep"), 1)
        self.assertEqual(before.count(b"cmd summon demo:lamb"), 2)
        self.assertIn(b"type=demo:lamb", after)
        self.assertIn(b"Age:-24000", before)
        self.assertIn(b"tag=decoy0", after)
        self.assertNotIn(b"cmd summon", after)
        self.assertIn(b"distance=..3.5", after)

    def test_typed_goals_and_reviewed_regeneration(self):
        self.compile_fixture(SOURCES)
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in self.root.joinpath("demo").glob("*.class"):
                archive.write(path, "demo/" + path.name)
            archive.writestr("assets/demo/lang/en_us.json", '{"entity.demo.river_fish":"Fish"}')
        _, classes, names, _ = goals.extract(jar)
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

    def test_controllers_are_selected_separately_and_refuse_replacements(self):
        control = goals.CONTROL
        navigation = goals.NAVIGATOR
        level = "net/minecraft/world/level/Level"
        self.compile_fixture({
            **SOURCES,
            level: "public class Level {}",
            ENTITY + "Mob": SOURCES[ENTITY + "Mob"].replace("public class Mob {", """
                public class Mob {
                    protected net.minecraft.world.entity.ai.control.MoveControl moveControl;
                    protected net.minecraft.world.entity.ai.navigation.PathNavigation navigation;
            """),
            control + "MoveControl": "public class MoveControl {}",
            goals.SMOOTH: """public class SmoothSwimmingMoveControl extends MoveControl {
                public SmoothSwimmingMoveControl(net.minecraft.world.entity.Mob m, int x, int y,
                                                float w, float l, boolean g) {}
            }""",
            navigation + "PathNavigation": "public class PathNavigation {}",
            navigation + "WaterBoundPathNavigation": """public class WaterBoundPathNavigation extends PathNavigation {
                public WaterBoundPathNavigation(net.minecraft.world.entity.Mob m, net.minecraft.world.level.Level l) {}
            }""",
            "demo/Swimmer": """
                import net.minecraft.world.entity.Mob;
                import net.minecraft.world.entity.ai.goal.FloatGoal;
                import net.minecraft.world.entity.ai.control.*;
                import net.minecraft.world.entity.ai.navigation.*;
                import net.minecraft.world.level.Level;
                class Swimmer extends Mob {
                    Swimmer() { moveControl = new SmoothSwimmingMoveControl(this, 85, 10, 0.75F, 0.5F, false); }
                    protected void registerGoals() { goalSelector.addGoal(1, new FloatGoal(this)); }
                    PathNavigation createNavigation(Level l) { return new WaterBoundPathNavigation(this, l); }
                }
                class Shore extends WaterBoundPathNavigation {
                    Shore(Mob m, Level l) { super(m, l); }
                }
                class Diver extends Mob {
                    protected void registerGoals() { goalSelector.addGoal(1, new FloatGoal(this)); }
                    PathNavigation createNavigation(Level l) { return new Shore(this, l); }
                }
                class Replaced extends Mob {
                    Replaced() { moveControl = new SmoothSwimmingMoveControl(this, 85, 10, 1F, 0.65F, true); }
                    protected void registerGoals() { goalSelector.addGoal(1, new FloatGoal(this)); }
                    PathNavigation createNavigation(Level l) { return new WaterBoundPathNavigation(this, l); }
                    void walk() { moveControl = null; navigation = null; }
                }
                class Conditional extends Mob {
                    Conditional(boolean wet) {
                        if (wet) moveControl = new SmoothSwimmingMoveControl(this, 85, 10, 1F, 0.65F, true);
                    }
                    protected void registerGoals() { goalSelector.addGoal(1, new FloatGoal(this)); }
                    PathNavigation createNavigation(Level l) { return new WaterBoundPathNavigation(this, l) {}; }
                }
                class Shadow extends Mob {
                    MoveControl moveControl;
                    Shadow() { moveControl = new SmoothSwimmingMoveControl(this, 85, 10, 1F, 0.65F, true); }
                    protected void registerGoals() { goalSelector.addGoal(1, new FloatGoal(this)); }
                }
                class Overloaded extends Mob {
                    Overloaded() { moveControl = new SmoothSwimmingMoveControl(this, 85, 10, 1F, 0.65F, true); }
                    Overloaded(int n) { moveControl = new SmoothSwimmingMoveControl(this, 80, 10, 1F, 0.65F, true); }
                    protected void registerGoals() { goalSelector.addGoal(1, new FloatGoal(this)); }
                }""",
        })
        jar = self.root / "swimmer.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("*.class"):
                archive.write(path, "demo/" + path.name)
        _, classes, _, controls = goals.extract(jar)
        policy = goals.suggestions(classes, {"demo:swimmer"}, controls)
        self.assertEqual(policy["demo:swimmer"]["navigator"], "WaterBoundPathNavigation")
        self.assertEqual(policy["demo:swimmer"]["move_control"], "SmoothSwimmingMoveControl")
        rust = goals.module(goals.select(classes, policy, controls)).decode()
        self.assertIn("MobNavigator::Swimming", rust)
        self.assertIn("max_turn_x: 85, max_turn_y: 10, water_speed: 0.75, land_speed: 0.5, apply_gravity: false", rust)
        for name in ("Replaced", "Conditional", "Overloaded", "Shadow"):
            rule = dict(policy["demo:swimmer"], **{"class": "demo/" + name})
            with self.assertRaisesRegex(ValueError, "navigator"):
                goals.select(classes, {"demo:swimmer": rule}, controls)
            del rule["navigator"]
            with self.assertRaisesRegex(ValueError, "controller"):
                goals.select(classes, {"demo:swimmer": rule}, controls)
        bare = goals.suggestions(classes, {"demo:swimmer"})
        self.assertNotIn("steering", goals.module(goals.select(classes, bare, controls)).decode())
        binding = controls["demo/Diver"]["navigation_binding"]
        rule = {"demo:diver": {"class": "demo/Diver", "goals": ["FloatGoal"]}}
        spec = dict(binding, navigator="AmphibiousSwimmer", species=list(rule))
        self.assertNotIn("configure_navigator", goals.module(goals.select(classes, rule, controls)).decode())

        def select_nav():
            path = self.root / "goal-adapters.json"
            path.write_text(json.dumps([spec]))
            return goals.select(classes, rule, controls, adapters=port_goal_bindings.adapters(path, rule))

        self.assertIn("MobNavigator::AmphibiousSwimmer", goals.module(select_nav()).decode())
        rule["demo:diver"]["class"] = "demo/Replaced"
        with self.assertRaisesRegex(ValueError, "navigator"):
            select_nav()
        rule["demo:diver"]["class"] = "demo/Diver"
        spec["sha256"] = "a" * 64
        with self.assertRaisesRegex(ValueError, "navigator"):
            select_nav()
        spec["navigator"] = "Unknown"
        with self.assertRaisesRegex(ValueError, "invalid navigator"):
            select_nav()

    def test_target_probe_demands_all_three_transitions_from_the_same_case(self):
        cases = [dict(id="demo:rival", fallback="minecraft:iron_golem"), dict(id="demo:lone", fallback=None)]
        commands = port_targets.commands(cases, ())
        self.assertEqual(sum("cmd summon minecraft:iron_golem" in step for step in commands), 1)
        log = ("  ok: port_targets 0 0 minecraft:iron_golem\n  ok: port_targets 0 1 minecraft:player\n"
               "  ok: port_targets 0 2 minecraft:iron_golem\n  ok: port_targets 1 0 minecraft:player\n"
               "  ok: port_targets 1 1 none\n  ok: port_targets 1 2 minecraft:player\n")
        for bad in (log.replace("1 1 none", "1 1 minecraft:player"), log.replace("0 2 ", "1 2 "), log[:-42]):
            with self.assertRaisesRegex(ValueError, "target transitions"):
                port_targets.apply_results(bad, cases)
        port_targets.apply_results(log, cases)
        self.assertEqual(cases[1]["observed"][1], {"mode": "creative", "target": "none"})

    def test_class_operands_do_not_enable_target_or_avoid_goals(self):
        owner = "demo/Stalker"
        cls = ("CLASS", "Ldemo/AbstractRival;")
        avoid = AI + "AvoidEntityGoal"
        nearest = AI + goals.NEAREST
        avoid_desc = f"({goals.PATHFINDER}{goals.CLASS}FDD)V"
        near_desc = f"({goals.MOB}{goals.CLASS}IZZ{goals.PREDICATE})V"

        def row(goal, descriptor, args, *, selector=None, constructor=None):
            field = selector or ("targetSelector" if goal == nearest else "goalSelector")
            code = [("ALOAD_0",), ("GETFIELD", owner, field, f"L{goals.SELECTOR};"),
                    ("INT", "4"), ("NEW", goal), ("DUP",), ("ALOAD_0",), *args,
                    ("INVOKESPECIAL", constructor or goal, "<init>", descriptor), next(iter(goals.ADD))]
            return goals.registration(owner, code, {})

        flags = [cls, ("INT", "20"), ("INT", "0"), ("INT", "1"), ("ACONST_NULL",)]
        speeds = [cls, ("FLOAT", "10.0"), ("DOUBLE", "0.8"), ("DOUBLE", "1.3")]
        near = row(nearest, near_desc, flags)
        flee = row(avoid, avoid_desc, speeds)
        self.assertEqual(near["class_operand"], dict(descriptor=near_desc, target=cls[1],
                                                     check_interval=20, check_visibility=False,
                                                     check_can_navigate=True))
        self.assertEqual(flee["class_operand"], dict(descriptor=avoid_desc, target=cls[1],
                                                     distance=10.0, speeds=[0.8, 1.3]))
        for goal in (near, flee):
            self.assertIn("review", goal)
            self.assertNotIn("sdk", goal)
            self.assertNotIn("literal", goal)
        plan = goals.target_plans(dict(classes={owner: [near, flee]},
                                       entities={"supported": {"demo:hunter": {"class": owner}}}))
        self.assertIn("review", plan["demo:hunter"])
        self.assertNotIn("draft", plan["demo:hunter"])
        self.assertNotIn("AvoidEntityGoal", goals.SIGNATURES)
        for name in (goals.NEAREST, "AvoidEntityGoal"):
            with self.assertRaisesRegex(ValueError, "invalid goal selection|unsupported"):
                goals.select({owner: [near, flee]}, {"demo:hunter": {"class": owner, "goals": [name]}})
        for bad in (row(nearest, near_desc, flags[:-1] + [("?",)]),
                    row(nearest, near_desc, [cls, ("INT", "?"), *flags[2:]]),
                    row(nearest, near_desc, [cls, ("INT", "65536"), *flags[2:]]),
                    row(nearest, near_desc, [cls, ("INT", "1"), ("INT", "2"), *flags[3:]]),
                    row(nearest, near_desc, [("CLASS", "Ldemo//Rival;"), *flags[1:]]),
                    row(avoid, avoid_desc, speeds, selector="targetSelector"),
                    row(avoid, avoid_desc, speeds, constructor=nearest),
                    row(avoid, avoid_desc.replace("FDD", "DDD"), speeds),
                    row(avoid, avoid_desc, speeds + [("?",)]),
                    row(avoid, avoid_desc, [("GETSTATIC", "demo/Static", "TARGET", goals.CLASS), *speeds[1:]]),
                    row(avoid, avoid_desc, [cls, ("FLOAT", "inf"), *speeds[2:]]),
                    row(avoid, avoid_desc, [cls, ("FLOAT", "?"), *speeds[2:]]),
                    row(avoid, avoid_desc, [*speeds[:2], ("LOAD", "0"), speeds[-1]])):
            with self.subTest(bad=bad):
                self.assertNotIn("class_operand", bad)
                self.assertNotIn("sdk", bad)

    def test_timed_targets_preserve_flags_and_reject_predicates(self):
        self.compile_fixture({
            **SOURCES,
            ENTITY + "animal/IronGolem": "public class IronGolem {}",
            AI + "AvoidEntityGoal": """
                import net.minecraft.world.entity.PathfinderMob;
                public class AvoidEntityGoal extends Goal {
                    public AvoidEntityGoal(PathfinderMob m, Class<?> c, float r, double a, double b) {}
                    public AvoidEntityGoal(PathfinderMob m, Class<?> c, float r, double a, double b,
                                           java.util.function.Predicate<?> p) {}
                }""",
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
                class Rival extends PathfinderMob {
                    protected void registerGoals() {
                        targetSelector.addGoal(4, new NearestAttackableTargetGoal(this, IronGolem.class, true));
                        targetSelector.addGoal(1, new HurtByTargetGoal(this));
                        targetSelector.addGoal(2, new NearestAttackableTargetGoal(this, Player.class, true));
                    }
                }
                class Prey extends PathfinderMob {
                    protected void registerGoals() {
                        goalSelector.addGoal(3, new AvoidEntityGoal(this, Player.class, 8.0F, 1.4, 1.2));
                        goalSelector.addGoal(4, new AvoidEntityGoal(this, Mob.class, 6.0F, 1.1, 1.0, e -> true));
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
            for name in ("Hunter", "Uncertain", "Rival", "Prey"):
                archive.write(self.root / f"demo/{name}.class", f"demo/{name}.class")
        _, classes, _, _ = goals.extract(jar)
        rows = classes["demo/Hunter"]
        self.assertEqual(rows[1]["sdk"], dict(nearest="minecraft:player", check_interval=10,
                                              check_visibility=True, check_can_navigate=False))
        self.assertEqual(rows[2]["sdk"], dict(nearest="minecraft:iron_golem", check_interval=10,
                                              check_visibility=False, check_can_navigate=True))
        self.assertEqual(rows[3]["sdk"]["check_interval"], 0)
        self.assertEqual(rows[4]["sdk"], rows[1]["sdk"])
        uncertain = classes["demo/Uncertain"]
        self.assertEqual(["sdk" in row for row in uncertain], [False] * 4 + [True])
        self.assertEqual(["class_operand" in row for row in uncertain], [False, False, True, False, False])
        self.assertEqual(uncertain[2]["class_operand"]["target"], goals.MOB)
        plain, filtered = classes["demo/Prey"]
        self.assertEqual(plain["class_operand"]["speeds"], [1.4, 1.2])
        self.assertEqual(plain["class_operand"]["target"], goals.PLAYER)
        self.assertNotIn("class_operand", filtered)
        self.assertNotIn("sdk", plain)
        entities = {"supported": {"demo:" + cls.lower(): {"class": "demo/" + cls}
                                  for cls in ("Hunter", "Uncertain", "Rival")}}
        plans = goals.target_plans(dict(classes=classes, entities=entities))
        self.assertIn("repeated", plans["demo:hunter"]["review"])
        self.assertIn("predicate", plans["demo:uncertain"]["review"])
        plan = plans["demo:rival"]
        self.assertEqual([g["priority"] for g in plan["targets"]], [2, 4])
        self.assertEqual(plan["fallback"], "minecraft:iron_golem")
        chosen = goals.select(classes, {"demo:rival": plan["draft"]})["demo:rival"]
        self.assertEqual([g["priority"] for g in chosen], [4, 1, 2])
        classes["demo/Rival"][0]["priority"] = 2
        tied = goals.target_plans(dict(classes=classes, entities=entities))["demo:rival"]
        self.assertIn("tied", tied["review"])
        self.assertNotIn("draft", tied)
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
        release, classes, _, _ = goals.extract(jar)
        rows = classes["demo/Squid"]
        # Reading parent classes for geometry must leave custom goal contracts intact.
        combined, = goals.batch([dict(port="demo", jar=str(jar))], with_sounds=True)["releases"]
        self.assertEqual(combined["classes"]["demo/Squid"], rows)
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

    def test_review_one_goal_across_species_and_refuse_changed_calls(self):
        self.compile_fixture({
            **SOURCES,
            "demo/Nest": """
                import net.minecraft.world.entity.*;
                import net.minecraft.world.entity.ai.goal.*;
                class Nest extends FloatGoal {
                    Nest(Mob owner, int ticks, double speed) { super(owner); }
                }
                class A extends Mob {
                    protected void registerGoals() {
                        goalSelector.addGoal(1, new FloatGoal(this));
                        goalSelector.addGoal(2, new Nest(this, 100, 1.0));
                    }
                }
                class B extends Mob {
                    protected void registerGoals() { goalSelector.addGoal(7, new Nest(this, 100, 1.0)); }
                }
                class C extends Mob {
                    protected void registerGoals() { goalSelector.addGoal(2, new Nest(this, 101, 1.0)); }
                }
                class F extends Mob {
                    protected void registerGoals() {
                        goalSelector.addGoal(5, new Nest(this, 102, 0.5) {
                            Mob parent() { return F.this; }
                        });
                    }
                }
                class D extends Mob {
                    int ticks;
                    protected void registerGoals() { goalSelector.addGoal(2, new Nest(this, ticks, 1.0)); }
                }
                class SharedGoal extends FloatGoal {
                    SharedGoal(Mob owner, boolean enabled) { super(owner); }
                    boolean follows() { return false; }
                }
                class E extends Mob {
                    protected void registerGoals() {
                        goalSelector.addGoal(4, new SharedGoal(this, true) {
                            boolean follows() { return E.this != null; }
                        });
                    }
                }""",
        })
        jar = self.root / "nest.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for name in ("A", "B", "C", "D", "Nest", "E", "E$1", "SharedGoal", "F", "F$1"):
                path = f"demo/{name}.class"
                archive.write(self.root / path, path)
        _, classes, _, _ = goals.extract(jar)
        groups = port_goal_bindings.families(classes)
        common, single = [g for g in groups if g["bind"] == "demo/Nest"]
        anonymous, = [g for g in groups if g["bind"] == "demo/E$1"]
        captured, = [g for g in groups if g["bind"] == "demo/F$1"]
        self.assertEqual(anonymous["arguments"], ["THIS", "INT 1"])
        self.assertEqual(list(anonymous["parents"]), ["demo/SharedGoal"])
        self.assertEqual(common["arguments"], ["INT 100", "DOUBLE 1.0"])
        self.assertEqual([use["priority"] for use in common["uses"]], [2, 7])
        self.assertEqual(single["arguments"][0], "INT 101")
        owners = {f"demo/{name.upper()}": {f"demo:{name}"} for name in "abcd"}
        proposal, = port_goal_bindings.drafts(classes, owners)
        draft = proposal["draft"]
        self.assertEqual(draft["species"], ["demo:a", "demo:b", "demo:c"])
        self.assertEqual(draft["ranges"], [[100, 101], [1.0, 1.0]])
        self.assertEqual([call["priority"] for call in proposal["calls"]], [2, 7, 2])
        # A single class shared between multiple species cannot establish both registrations.
        owners["demo/C"].add("demo:other")
        exact_draft, = port_goal_bindings.drafts(classes, owners)
        self.assertEqual(exact_draft["draft"]["arguments"], common["arguments"])
        self.assertEqual(exact_draft["draft"]["species"], ["demo:a", "demo:b"])
        spec = {k: common[k] for k in ("bind", "sha256", "descriptor", "arguments")}
        policy = {"demo:a": {"class": "demo/A", "goals": ["FloatGoal"]},
                  "demo:b": {"class": "demo/B", "goals": []}}
        spec.update(controls=["MOVE", "JUMP"], rust="crate::layers::Nest", species=list(policy))
        path = self.root / "goal-rules.json"

        def select():
            path.with_name("goal-adapters.json").write_text(json.dumps([spec]))
            return goals.select(classes, policy, adapters=port_goal_bindings.adapters(path, policy))

        rust = goals.module(select()).decode()
        self.assertEqual(rust.count("stateful.add::<crate::layers::Nest>"), 2)
        self.assertIn("priority: 7, controls: goal_control::MOVE | goal_control::JUMP", rust)
        spec["check"] = "../outside"
        with self.assertRaisesRegex(ValueError, "invalid goal adapter"):
            select()
        spec["check"] = "unknown-template"
        with self.assertRaisesRegex(ValueError, "missing goal adapter"):
            select()
        spec["check"] = "bottom-swimming"
        eggs = {"demo:blue_egg": {"entity": "demo:a"}, "demo:red_egg": {"entity": "demo:b"}}
        checks = port_goal_checks.cases(policy, select(), eggs=eggs)
        script = port_goal_checks.scenario("demo", checks).decode()
        self.assertEqual(script.count("minecraft:dispenser[facing=up]"), 2)
        self.assertIn("container.0 with demo:red_egg", script)
        self.assertIn(f'custom:{int(spec["sha256"][:16], 16)}', script)
        self.assertNotIn("{{kind}}", script)
        self.assertEqual(goals.module(select()).decode(), rust)
        checks = port_goal_checks.cases(policy, select(), eggs={"demo:red_egg": eggs["demo:red_egg"]})
        mixed = port_goal_checks.scenario("demo", checks).decode()
        self.assertIn("cmd summon demo:a ", mixed)
        self.assertNotIn("cmd summon demo:b ", mixed)
        self.assertEqual(mixed.count("minecraft:dispenser[facing=up]"), 1)
        self.assertIn("container.0 with demo:red_egg", mixed)
        with self.assertRaisesRegex(ValueError, "demo:a: .*unique release spawn egg"):
            port_goal_checks.scenario("demo", port_goal_checks.cases(policy, select()))
        eggs["demo:other_egg"] = {"entity": "demo:a"}
        with self.assertRaisesRegex(ValueError, "demo:a: .*unique release spawn egg"):
            port_goal_checks.scenario("demo", port_goal_checks.cases(policy, select(), eggs=eggs))
        del spec["check"]
        for field, invalid in (("arguments", ["INT 101", "DOUBLE 1.0"]), ("controls", ["TARGET"]),
                               ("descriptor", "(Ldemo/A;ID)V"), ("sha256", "b" * 64)):
            old, spec[field] = spec[field], invalid
            with self.assertRaisesRegex(ValueError, "changed or ambiguous"):
                select()
            spec[field] = old
        exact = spec.copy()
        policy["demo:c"] = {"class": "demo/C", "goals": []}
        spec = dict(draft, controls=["MOVE", "JUMP"], rust="crate::layers::Nest")
        self.assertEqual(goals.module(select()).count(b"stateful.add::<crate::layers::Nest>"), 3)
        spec.update(ranges=[[1, 120], [0.1, 2.0]], species=list(policy))
        chosen = select()
        rust = goals.module(chosen).decode()
        self.assertEqual(rust.count("fn release_parameters(kind: &str) -> Option<(i32, f64)>"), 1)
        self.assertIn('"demo:a" => Some((100, 1.0))', rust)
        self.assertIn('"demo:c" => Some((101, 1.0))', rust)
        chosen["demo:c"][0]["sdk"]["parameters"].pop()
        with self.assertRaisesRegex(ValueError, "ambiguous parameters"):
            goals.module(chosen)
        for limits, reason in (([1, 100], "outside reviewed"), ([True, 121], "finite bounds")):
            spec["ranges"][0] = limits
            with self.assertRaisesRegex(ValueError, reason):
                select()
        spec["ranges"][0] = [1, 120]
        policy["demo:c"]["class"] = "demo/D"
        with self.assertRaisesRegex(ValueError, "changed or ambiguous"):
            select()
        del policy["demo:c"]
        spec = exact
        classes["demo/B"] *= 2
        with self.assertRaisesRegex(ValueError, "changed or ambiguous"):
            select()
        classes["demo/B"] = []
        with self.assertRaisesRegex(ValueError, "missing custom"):
            select()
        policy = {"demo:e": {"class": "demo/E", "goals": []}}
        spec = {k: anonymous[k] for k in ("bind", "sha256", "descriptor", "arguments", "parents")}
        spec.update(controls=["MOVE"], rust="crate::pets::Follow", species=list(policy))
        self.assertIn("crate::pets::Follow", goals.module(select()).decode())
        spec["parents"] = {"demo/SharedGoal": "a" * 64}
        with self.assertRaisesRegex(ValueError, "changed or ambiguous"):
            select()
        policy = {"demo:f": {"class": "demo/F", "goals": []}}
        spec = {k: captured[k] for k in ("bind", "sha256", "descriptor", "parents")}
        spec.update(controls=["MOVE"], rust="crate::layers::Nest", species=list(policy),
                    ranges=[[100, 102], [0.5, 1.0]])
        self.assertIn('"demo:f" => Some((102, 0.5))', goals.module(select()).decode())
        with self.assertRaisesRegex(ValueError, "numeric range"):
            port_goal_bindings.parameters(anonymous, [[0, 1]])
        spec["parents"] = {"demo/Nest": "b" * 64}
        with self.assertRaisesRegex(ValueError, "changed or ambiguous"):
            select()

    def test_equal_priority_order_across_host_phases(self):
        rows = [{"constructor": AI + "PanicGoal", "priority": 5, "selector": "goals",
                 "sdk": {"navigation": "ESCAPE_DANGER", "speed": 1.0}},
                {"constructor": AI + "FloatGoal", "priority": 5, "selector": "goals", "sdk": {"native": "Swim"}}]
        rule = {"class": "demo.Frog", "goals": ["PanicGoal", "FloatGoal"]}
        with self.assertRaisesRegex(ValueError, "selector order"):
            goals.select({"demo/Frog": rows}, {"demo:frog": rule})


if __name__ == "__main__":
    unittest.main()
