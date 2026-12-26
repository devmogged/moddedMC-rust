"""Exercise the read-only pack plan with an unseen release and a maintained port."""

import io
import json
import unittest
import zipfile
from contextlib import redirect_stdout
from unittest.mock import patch

import port_actions
import port_batch
import port_goals
import port_native
import port_plan
import port_registry
from port_test_fixture import JavaFixture
from test_port_goals import SOURCES


class PlanTest(JavaFixture):
    def plan(self, path, *args, status=0):
        with redirect_stdout(io.StringIO()) as out:
            self.assertEqual(port_batch.main([str(path), "--plan", "--json", *args]), status)
        return json.loads(out.getvalue())

    def test_shared_goal_filters_keep_all_callers_and_unrelated_drift(self):
        helper = dict(draft=dict(bind="demo/Nest", species=["demo:bird", "demo:hen"]), calls=[{}, {}])
        release = dict(port="birds", sha256="a" * 64, goals=dict(adapters=[helper]))
        report = dict(releases=[release], drift=[dict(port="other", status="review")])
        selected = port_plan.shared_goals(report, ["demo:hen", "*/Nest"])
        entry, = selected["adapters"]
        self.assertEqual(entry["draft"]["species"], ["demo:bird", "demo:hen"])
        self.assertEqual(entry["sha256"], release["sha256"])
        self.assertEqual(selected["drift"], report["drift"])
        with self.assertRaisesRegex(ValueError, "no shared goal"):
            port_plan.shared_goals(report, ["demo:hen", "unseen"])

    def test_navigation_draft_requires_multiple_unambiguous_unbound_factories(self):
        binding = dict(bind="demo/Shore", sha256="b" * 64)
        owners = {"demo:a": {"class": "A"}, "demo:b": {"class": "B"}, "demo:c": {"class": "B"},
                  "demo:d": {"class": "D"}}
        row = dict(entities=dict(supported=owners), classes={}, suggestions={},
                   controllers={c: dict(navigation_binding=binding) for c in "ABCD"})
        draft, = port_plan.goal_report(row, "demo", {}, [])["adapters"]
        self.assertEqual(draft["draft"], dict(binding, species=["demo:a", "demo:d"]))
        bound = dict(path="src/release_goals.rs", status="matches", adapters={"demo:d": ["demo/Shore"]})
        self.assertFalse(port_plan.goal_report(row, "demo", {}, [bound])["adapters"])

    def test_prospective_port_and_edited_output(self):
        self.compile_fixture(SOURCES)
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as release:
            for path in (self.root / "demo").glob("*.class"):
                release.write(path, "demo/" + path.name)
            release.writestr("assets/demo/lang/en_us.json", '{"entity.demo.river_fish":"Fish"}')
            release.writestr("data/demo/tags/items/fish.json", '{"values":["minecraft:cod"]}')
        port = self.root / "new"
        report = self.plan(jar, "--port-dir", str(port))
        self.assertFalse(port.exists())
        row, = report["releases"]
        self.assertFalse(row["existing"])
        self.assertEqual(row["candidates"][0]["path"], "demo/tags/item/fish.json")
        self.assertEqual(row["goals"]["supported"], 3)
        self.assertIn("demo/Guarded", row["goals"]["review"])
        self.assertIn("demo:river_fish", row["goals"]["suggestions"])
        # The same class has two unsupported FloatGoal registrations.
        gap, = [r for r in report["goal_constructors"] if r["constructor"] == port_goals.AI + "FloatGoal"]
        self.assertEqual(gap["classes"], 1)

        port.mkdir()
        (port / "Cargo.toml").touch()
        policy = port / "goal-rules.json"
        policy.write_text(json.dumps(row["goals"]["suggestions"]))
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_native.main([str(jar), "--port", str(port), "--goals", str(policy), "--write"]), 0)
        manifest = self.root / "releases.json"
        manifest.write_text(json.dumps([dict(jar=str(jar), port=str(port), against=str(jar))]))
        row, = self.plan(manifest)["releases"]
        self.assertEqual(row["generated"][0]["status"], "matches")
        self.assertFalse(row["goals"]["suggestions"])
        self.assertEqual(row["methods"], {})

        output = port / "src/release_goals.rs"
        output.write_text("// custom")
        drift, = self.plan(manifest, status=1)["drift"]
        self.assertEqual(drift["status"], "differs")
        self.assertEqual(output.read_text(), "// custom")

    def test_engine_update_rechecks_calls_even_with_identical_release(self):
        jar = self.root / "events.jar"
        with zipfile.ZipFile(jar, "w") as release:
            release.writestr("data/demo/tags/items/fish.json", '{"values":["minecraft:cod"]}')
        port = self.root / "demo"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").touch()
        source = port / "src/lib.rs"
        source.write_text('''fn rattle(world: World, id: &str, event: &str) {
    fx.play_sound(world, center(x, z), id, 5, 1., 1.);
    fx.emit_game_event(world, event, pos, Some(mob.id()));
}
fn play() {
    /* /* nested */ world.emit_game_event("minecraft:stale", pos, None); */
    let _ = r#"fx.play_sound(world, pos, "minecraft:stale", 5, 1., 1.);"#;
    rattle(world, "minecraft:entity.cat.step", "minecraft:entity_roar");
    world.emit_game_event("minecraft:eat", [0., 1., 2.], None);
    fx.particles(world, "demo:puff", pos, [0.; 3], 1., 2);
    mob.add_effect("minecraft:speed", 2, 0, false, true);
    mob.attribute_value(lookup("minecraft:unknown"));
    // mob.remove_effect("minecraft:stale");
}
''')
        files = {"sounds": ["entity.cat.step"], "game_event": [{"name": "eat"}, {"name": "entity_roar"}],
                 "particles": [], "effect": {"speed": {}}, "attributes": {}}
        args = ("--port-dir", str(port), "--against", str(jar))
        with patch.object(port_registry, "ASSETS", self.root):
            for name, values in files.items():
                (self.root / (name + ".json")).write_text(json.dumps(values))
            before = self.plan(jar, *args)
            old = before["releases"][0]["registry_references"]
            self.assertEqual(old, dict(checked={"sounds": 1, "game_event": 2, "effect": 1}, missing=[]))
            (self.root / "game_event.json").write_text('[{"name":"eat"},{"name":"entity_action"}]')
            after = self.plan(jar, *args)
            (self.root / "game_event.json").unlink()
            self.assertIsNone(self.plan(jar, *args)["releases"][0]["registry_references"])
        self.assertNotEqual(before["registry_sha256"]["game_event"], after["registry_sha256"]["game_event"])
        self.assertEqual(after["releases"][0]["registry_references"]["missing"], [
            dict(path=str(source), line=8, method="rattle -> emit_game_event", registry="game_event",
                 id="minecraft:entity_roar")])

    def test_rule_errors_do_not_hide_other_outputs(self):
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as release:
            release.writestr("data/demo/worldgen/biome/bay.json", json.dumps({"spawners": {
                "water_ambient": [{"type": "demo:eel", "weight": 1, "minCount": 1, "maxCount": 2}]}}))
        (self.root / "Cargo.toml").touch()
        (self.root / "goal-rules.json").write_text("{}")
        (self.root / "spawn-rules.json").write_text('{"demo:eel":{"location":"in_water","carrier_rules":false}}')
        report = self.plan(jar, "--port-dir", str(self.root), status=1)
        bad, missing = report["drift"]
        self.assertIn("nonempty map", bad["reason"])
        self.assertEqual((missing["status"], missing["registrations"]), ("missing", 1))
        self.assertFalse((self.root / "src").exists())

    def test_reject_mixed_release_digests(self):
        with self.assertRaisesRegex(ValueError, "release changed"):
            port_plan.build({"releases": [dict(sha256="a", port="demo", previous_sha256=None)]},
                            {"releases": [dict(sha256="b")]}, [dict(port="demo", jar=str(self.jar()))])

    def test_plan_preserves_exact_event_and_open_mechanic_without_claiming_a_pass(self):
        impact = "net/minecraftforge/event/entity/ProjectileImpactEvent"
        annotation = "net/minecraftforge/eventbus/api/SubscribeEvent"
        self.compile_fixture({
            annotation: "public @interface SubscribeEvent {}",
            impact: "public class ProjectileImpactEvent {}",
            "demo/Listener": """public class Listener {
                @net.minecraftforge.eventbus.api.SubscribeEvent
                public void onImpact(net.minecraftforge.event.entity.ProjectileImpactEvent event) {}
                public void onImpact(int notAnEvent) {}
            }""",
        })
        jar = self.jar()
        with zipfile.ZipFile(jar, "a") as archive:
            archive.write(self.root / "demo/Listener.class", "demo/Listener.class")
        tests = self.root / "tests"
        (tests / "scenarios").mkdir(parents=True)
        (tests / "scenarios/step.txt").touch()
        (self.root / "docs").mkdir()
        (self.root / "docs/MECHANICS.md").write_text("## Creatures\n- [ ] Movement\n")
        handler = f"demo/Listener.onImpact(L{impact};)V"
        action = dict(mechanic=["Creatures", "Movement"], scenarios=["step"], review="First contact.")
        (self.root / "hook-checks.json").write_text(json.dumps({handler: action}))
        with patch.object(port_actions, "TESTS", tests):
            report = self.plan(jar, "--port-dir", str(self.root))
        hooks = report["releases"][0]["hooks"]
        self.assertEqual(hooks["triage"], {"unknown/linked": 1})
        self.assertEqual(list(hooks["sites"]), [handler])
        task = hooks["sites"][handler]
        self.assertEqual((task["kinds"], task["targets"]), (["subscriber"], [impact]))
        self.assertEqual(task["operations"], ["moddedmc:mobs.on_projectile_impact"])
        self.assertEqual(task["scenarios"], ["step"])
        self.assertEqual(task["mechanic"], dict(heading="Creatures", label="Movement", line=2, checked=False))
        self.assertNotIn("passed", task)

    def test_missing_handler_and_check_require_review(self):
        manifest = self.root / "hook-checks.json"
        manifest.write_text(json.dumps({"demo/Event.use()V": dict(review="use", rust="src/use.rs",
                                                                   scenarios=["demo-missing"])}))
        report = self.plan(self.jar(), "--port-dir", str(self.root), status=1)
        self.assertEqual(len(report["drift"]), 3)
        self.assertIn("handler not found", report["drift"][0]["reason"])
        self.assertTrue(report["drift"][2]["reason"].endswith("demo-missing.txt"))

    def jar(self):
        path = self.root / "empty.jar"
        with zipfile.ZipFile(path, "w"):
            pass
        return path


if __name__ == "__main__":
    unittest.main()
