"""Configuration read paths are static triage evidence, not runtime coverage."""

import json
from unittest.mock import patch
import zipfile

import port_actions
import port_hooks
import port_plan
from port_test_fixture import JavaFixture


class SettingLinksTest(JavaFixture):
    def test_exact_selector_distinguishes_caller_status_sibling_methods_and_source_module(self):
        zeta = "org/violetmoon/zeta/"
        event = zeta + "event/play/entity/player/ZRightClickBlock"
        self.compile_fixture({
            zeta + "module/ZetaLoadModule": """public @interface ZetaLoadModule {
                boolean enabledByDefault() default true;
                boolean clientReplacement() default false;
            }""",
            zeta + "config/Config": "public @interface Config {}",
            zeta + "event/bus/PlayEvent": "public @interface PlayEvent {}",
            zeta + "event/bus/LoadEvent": "public @interface LoadEvent {}",
            zeta + "event/load/ZConfigChanged": "public class ZConfigChanged {}",
            event: "public class ZRightClickBlock {}",
            "demo/Example": """
                import org.violetmoon.zeta.module.ZetaLoadModule;
                import org.violetmoon.zeta.config.Config;
                import org.violetmoon.zeta.event.bus.PlayEvent;
                import org.violetmoon.zeta.event.play.entity.player.ZRightClickBlock;
                @ZetaLoadModule class Features {
                    @PlayEvent void click(ZRightClickBlock e) { click(); }
                    static int click() { return Ranges.limit(); }
                    @PlayEvent void write(ZRightClickBlock e) { Ranges.range = 1; }
                    @PlayEvent void virtual(ZRightClickBlock e) { new Ranges().value(); }
                    @PlayEvent void overload(ZRightClickBlock e) { Ranges.limit(2); }
                }
                @ZetaLoadModule(enabledByDefault=false) class Ranges {
                    @Config static int range = 2;
                    @Config static int other = 3;
                    @org.violetmoon.zeta.event.bus.LoadEvent
                    void changed(org.violetmoon.zeta.event.load.ZConfigChanged e) { int a = other; }
                    static int limit() { return range; }
                    static int limit(int n) { return other; }
                    int value() { return range; }
                    @PlayEvent void separate(ZRightClickBlock e) { limit(); }
                }
                @ZetaLoadModule(clientReplacement=true) class Render {
                    @PlayEvent void show(ZRightClickBlock e) { Ranges.limit(); }
                }
            """,
        })
        path = self.root / "example.jar"
        with zipfile.ZipFile(path, "w") as jar:
            for file in (self.root / "demo").glob("*.class"):
                jar.write(file, file.relative_to(self.root))
        entries = [dict(port=str(self.root), jar=str(path))]
        click, other, render = [f"demo/{name}(L{event};)V"
                                for name in ("Features.click", "Ranges.separate", "Render.show")]
        (self.root / "hook-checks.json").write_text(json.dumps({
            click: dict(review="packet", scenarios=["reach"]), other: dict(review="separate input")}))
        (self.root / "scenarios").mkdir()
        (self.root / "scenarios/reach.txt").touch()
        field = "demo/Ranges.range:I"
        with patch.object(port_actions, "TESTS", self.root):
            row, = port_hooks.report(entries, patterns=[click, other, render])["releases"]
            loads, = port_hooks.report(entries, patterns=["demo/Ranges.changed(L*"])["releases"]
            reload = loads["triage"]["demo/Ranges.changed(Lorg/violetmoon/zeta/event/load/ZConfigChanged;)V"]
            self.assertEqual(reload["activity"], "load")
            # A discoverable setting read does not make an unmapped loader hook supported.
            self.assertEqual(reload["operations"], [])
            self.assertEqual(reload["sdk_review"], "unmapped")
            self.assertEqual(reload["settings_reads"]["demo/Ranges.other:I"]["module_default"], "disabled")
        self.assertEqual(set(row["triage"]), {click, other, render})
        self.assertNotIn("_access", row)
        chosen = dict(range=dict(declaring="demo/Ranges", keys=["range"], descriptor="STATIC:I"))
        plan = dict(port_plan.setting_read_plan(row, chosen))
        self.assertEqual(plan[click]["activity"], "default_on")
        self.assertEqual(plan[click]["checks"], ["reach"])
        self.assertEqual(plan[click]["settings_reads"][field], dict(
            generated=True, module_default="disabled", via=["demo/Features.click()I", "demo/Ranges.limit()I"]))
        self.assertEqual(plan[other]["activity"], "disabled")
        self.assertEqual(plan[other]["evidence"], "review_only")
        self.assertEqual(plan[other]["checks"], [])
        self.assertEqual(plan[render]["activity"], "client_only")
        self.assertEqual(plan[render]["evidence"], "unobserved")
        chosen["range"]["descriptor"] = "STATIC:Z"
        row["triage"][click]["evidence"] = "stale"
        stale = dict(port_plan.setting_read_plan(row, chosen))[click]
        self.assertFalse(stale["settings_reads"][field]["generated"])
        self.assertEqual(stale["checks"], [])

    def test_mixin_target_keeps_unknown_activation_separate_from_setting_owner(self):
        field = "demo/Feeder.chance:D"
        site = "demo/Goal.look()V"
        row = dict(hooks=[dict(owner="demo/Goal", method="look()V", kind="mixin", targets=["target.canUse"])],
                   _access={site: [field]}, modules={"demo/Feeder": dict(enabledByDefault=False)},
                   config={"demo/Feeder": {"chance:D": {}}}, actions={site: dict(scenarios=["inspect"])})
        row["triage"] = port_hooks.triage(row, {"target.canUse": dict(candidate="moddedmc:mob_ai.add_vanilla_goal")})
        port_hooks.bind_settings(row)
        selected = dict(feederChance=dict(declaring="demo/Feeder", keys=["chance"], descriptor="STATIC:D"))
        # A builder key may have the same spelling without identifying a Java field.
        selected["builderValue"] = dict(declaring="demo/Feeder", keys=["chance"], defaults=[0.25])
        result = dict(port_plan.setting_read_plan(row, selected))[site]
        self.assertEqual(result["activity"], "unknown")
        self.assertEqual(result["targets"], ["target.canUse"])
        self.assertEqual(result["kinds"], ["mixin"])
        self.assertEqual(result["native_fields"], {field: "feederChance"})
        self.assertEqual(result["settings_reads"][field]["module_default"], "disabled")
        self.assertEqual(result["checks"], ["inspect"])
        row["triage"][site]["settings_review"] = "incomplete"
        self.assertEqual(dict(port_plan.setting_read_plan(row, selected))[site]["checks"], [])

    def test_truncated_helper_search_is_not_a_read_proof(self):
        field = "demo/Options.limit:I"
        site = "demo/Actions.run()V"
        for edges in ({site: [field] + ["other"] * 64},
                      {site: ["a"], "a": ["b"], "b": ["c"], "c": [field, "d"], "d": [field]}):
            row = dict(_access=edges, config={"demo/Options": {"limit:I": {}}},
                       modules={}, triage={site: {"evidence": "unobserved"}})
            port_hooks.bind_settings(row)
            self.assertNotIn("settings_reads", row["triage"][site])
            self.assertEqual(row["triage"][site]["settings_review"], "incomplete")
