"""Offline Java hook and event discovery, including evidence that must stay out of rankings."""

import hashlib
import json
import re
import struct
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from unittest.mock import patch

import port_actions
import port_batch
import port_classfile
import port_hooks
import port_plan
from port_test_fixture import JavaFixture

MIXIN = "org/spongepowered/asm/mixin"
NEO = "net/neoforged/neoforge/event/entity/player/PlayerInteractEvent"
FABRIC = "net/fabricmc/fabric/api/event/player/UseBlockCallback"
CANDIDATE = "moddedmc:interaction.on_pre_use_on_block"
SOURCES = {
    MIXIN + "/Mixin": """public @interface Mixin {
        Class<?>[] value(); String[] targets(); int priority();
    }""",
    MIXIN + "/injection/At": """public @interface At {
        String value(); String target(); int ordinal();
    }""",
    MIXIN + "/injection/Inject": """public @interface Inject {
        String[] method(); At[] at(); boolean cancellable(); boolean remap();
    }""",
    "demo/Logic": """
        import org.spongepowered.asm.mixin.Mixin;
        import org.spongepowered.asm.mixin.injection.*;
        @Mixin(value=String.class, targets="demo.Block", priority=890)
        class Logic {
            static { if (true) throw new AssertionError("do not initialize this class"); }
            @Inject(method={"tick(I)V", "tick()V"}, cancellable=true, remap=false,
                    at=@At(value="INVOKE", target="Ldemo/Owner;test()V", ordinal=2))
            private void before(int i) { Math.abs(i); }
        }""",
    "net/neoforged/bus/api/SubscribeEvent": """
        @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
        public @interface SubscribeEvent { boolean receiveCanceled(); }""",
    NEO: "public class PlayerInteractEvent { public static class RightClickBlock {} }",
    "net/minecraftforge/eventbus/api/IEventBus": """
        public interface IEventBus {
            <T> void addListener(java.util.function.Consumer<T> callback);
            void register(Object listener);
        }""",
    "net/minecraftforge/event/RegisterCommandsEvent": "public class RegisterCommandsEvent {}",
    "net/neoforged/neoforge/client/event/ClientTickEvent": "public class ClientTickEvent {}",
    "net/fabricmc/fabric/api/event/Event": "public interface Event<T> { void register(T callback); }",
    FABRIC: """public interface UseBlockCallback {
        net.fabricmc.fabric.api.event.Event<UseBlockCallback> EVENT = null;
        void use(String context);
    }""",
    "net/minecraft/core/Registry": "public class Registry { public static void register(String id) {} }",
    "demo/Handlers": """
        import net.neoforged.bus.api.SubscribeEvent;
        import net.neoforged.neoforge.event.entity.player.PlayerInteractEvent.RightClickBlock;
        import net.minecraftforge.eventbus.api.IEventBus;
        import net.minecraftforge.event.RegisterCommandsEvent;
        import net.fabricmc.fabric.api.event.Event;
        import net.fabricmc.fabric.api.event.player.UseBlockCallback;
        class Handlers {
            @SubscribeEvent(receiveCanceled=true) public void use(RightClickBlock event) {}
            @SubscribeEvent(receiveCanceled=false) public void client(
                net.neoforged.neoforge.client.event.ClientTickEvent event) {}
            void setup(IEventBus bus, Event<UseBlockCallback> dynamic, String arg) {
                bus.addListener((RegisterCommandsEvent event) -> arg.length());
                bus.register(this);
                UseBlockCallback.EVENT.register(text -> {});
                dynamic.register(text -> {});
                net.minecraft.core.Registry.register("demo");
            }
        }""",
}


class BindingSelectionTest(unittest.TestCase):
    @unittest.skipUnless(
        (Path(__file__).resolve().parent.parent / "mods/create/hook-checks.json").is_file(),
        "mods/create/hook-checks.json is not checked out in sparse CI",
    )
    def test_release_redstone_bindings_do_not_claim_runtime_or_match_wrong_overload(self):
        mapping = port_hooks.aliases()
        owner = "com/simibubi/create/content/redstone/analogLever/AnalogLeverBlock"
        parent = "net/minecraft/world/level/block/FaceAttachedHorizontalDirectionalBlock"
        method = ("getDirectSignal(Lnet/minecraft/world/level/block/state/BlockState;"
                  "Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;"
                  "Lnet/minecraft/core/Direction;)I")
        exact = dict(owner=owner, method=method, kind="override",
                     targets=[parent + "." + method])
        wrong = dict(exact, method=method[:-1] + "J",
                     targets=[parent + "." + method[:-1] + "J"])
        row = dict(port="mods/create", hooks=[exact, wrong], registrations=[])
        port_actions.bind(row)
        triage = port_hooks.triage(row, mapping)
        self.assertEqual(triage[port_actions.key(exact)]["operations"],
                         ["moddedmc:interaction.on_redstone"])
        self.assertEqual(triage[port_actions.key(exact)]["evidence"], "linked")
        self.assertEqual(triage[port_actions.key(exact)]["activity"], "unknown")
        self.assertEqual(triage[port_actions.key(wrong)]["sdk_review"], "unmapped")
        self.assertEqual(triage[port_actions.key(wrong)]["evidence"], "unobserved")
        self.assertEqual(row["actions"][port_actions.key(exact)]["scenarios"], ["create-analog-lever"])
        port_hooks.select([row], ["mechanic:Create/Displays and redstone controls"])
        self.assertEqual(row["hooks"], [exact])

    def test_body_effect_is_separate_from_hook_registration_and_needs_server_evidence(self):
        call = "net/minecraft/world/entity/player/Player.causeFoodExhaustion(F)V"
        sample = dict(method="use()V", kind="override", targets=["base"], calls=[call])
        hooks = [dict(sample, owner="demo/Server"),
                 dict(sample, owner="demo/Client", client_only=True),
                 dict(sample, owner="demo/Truncated", truncated_calls=True),
                 dict(sample, owner="demo/Overload", calls=[call.replace("(F)", "(D)")])]
        result = port_hooks.triage(dict(hooks=hooks), {"base": dict(candidate="sdk.on_block_use")})
        server = result["demo/Server.use()V"]
        self.assertEqual(server["operations"], ["sdk.on_block_use"])
        self.assertEqual(server["effect_candidates"], ["moddedmc:interaction.add_exhaustion"])
        self.assertEqual(server["evidence"], "unobserved")
        for owner in ("Client", "Truncated", "Overload"):
            self.assertNotIn("effect_candidates", result[f"demo/{owner}.use()V"])

    def test_exact_helper_effects_do_not_change_registration_or_claim_runtime(self):
        root = "demo/Hook.apply()V"
        helper = "demo/Helper.apply()V"
        client = "demo/Client.apply()V"
        disabled = "demo/Disabled.apply()V"
        effect = "net/minecraft/server/level/ServerPlayer.clearFire()V"
        exhaustion = "net/minecraft/server/level/ServerPlayer.causeFoodExhaustion(F)V"
        hook = dict(owner="demo/Hook", method="apply()V", kind="override", targets=["event"])
        row = dict(hooks=[hook], modules={"demo/Disabled": {"enabledByDefault": False}},
                   _effect_access={
                       root: dict(refs=[helper, client, disabled], owner="demo/Hook", client_only=False),
                       helper: dict(refs=[effect, root], owner="demo/Helper", client_only=False),
                       client: dict(refs=[exhaustion], owner="demo/Client", client_only=True),
                       disabled: dict(refs=[exhaustion], owner="demo/Disabled", client_only=False),
                   })
        row["triage"] = port_hooks.triage(row, {"event": dict(candidate="sdk.hook")})
        port_hooks.bind_helper_effects(row)
        info = row["triage"][root]
        self.assertEqual(info["operations"], ["sdk.hook"])
        self.assertEqual(info["evidence"], "unobserved")
        self.assertEqual(info["effect_candidates"], ["moddedmc:mobs.set_on_fire"])
        self.assertEqual(info["effect_helper_paths"]["moddedmc:mobs.set_on_fire"],
                         dict(via=[helper], call=effect))
        # Effects remain candidates even when a general hook scenario is linked.
        row["actions"] = {root: dict(mechanic={"heading": "Demo", "label": "Damage"},
                                     scenarios=["ordinary-hook"])}
        row["triage"][root]["evidence"] = "linked"
        plan = dict(port_plan.body_effect_plan(row))[root]
        self.assertEqual(plan["evidence"], "candidate_only")
        self.assertEqual(plan["hook_scenarios"], ["ordinary-hook"])
        self.assertEqual(plan["helper_paths"], info["effect_helper_paths"])

    def test_static_callback_effect_is_not_attributed_to_registration_or_sibling_listener(self):
        root = "demo/Registration.setup()V"
        callback = "demo/Registration.allowed(Ljava/lang/String;)Z"
        hint = "Ldemo/Registration;allowed(Ljava/lang/String;)Z"
        helper = "demo/Helper.check()Z"
        effect = "net/minecraft/server/level/ServerPlayer.clearFire()V"
        hooks = [
            dict(owner="demo/Registration", method="setup()V", kind="listener",
                 targets=["allow"], callback_hint=hint),
            dict(owner="demo/Registration", method="setup()V", kind="listener",
                 targets=["other"], callback_hint="Ldemo/Registration;other()V"),
        ]
        row = dict(port="demo", hooks=hooks, registrations=[],
                   _effect_access={
                       callback: dict(refs=[helper], owner="demo/Registration", client_only=False),
                       helper: dict(refs=[effect], owner="demo/Helper", client_only=False),
                   },
                   _listener_effect_access={
                       root: [dict(target="allow", callback=callback, hint=hint, client_only=False)],
                   })
        row["triage"] = port_hooks.triage(row, {})
        port_hooks.bind_helper_effects(row)
        entry = row["triage"][root]
        self.assertNotIn("effect_candidates", entry)
        link, = entry["listener_effects"]
        self.assertEqual(link["sdk"], ["moddedmc:mobs.set_on_fire"])
        self.assertEqual(link["paths"]["moddedmc:mobs.set_on_fire"],
                         dict(via=[callback, helper], call=effect))
        self.assertEqual(link["evidence"], "candidate_only")
        self.assertEqual(entry["evidence"], "unobserved")
        plan = dict(port_plan.body_effect_plan(row))[root]
        self.assertEqual(plan["sdk"], [])
        self.assertEqual(plan["listener_callbacks"], [link])
        port_hooks.select([row], ["moddedmc:mobs.set_on_fire"])
        self.assertEqual(row["hooks"], [hooks[0]])

    def test_helper_effect_depth_limit_never_manufactures_a_complete_path(self):
        root = "demo/Hook.apply()V"
        nodes = [f"demo/Helper{i}.apply()V" for i in range(5)]
        effect = "net/minecraft/server/level/ServerPlayer.clearFire()V"
        owner = lambda m: m.partition(".")[0]
        graph = {a: dict(refs=[b], owner=owner(a), client_only=False)
                 for a, b in zip([root, *nodes], [*nodes, effect])}
        row = dict(hooks=[dict(owner="demo/Hook", method="apply()V", kind="override", targets=["event"])],
                   _effect_access=graph)
        row["triage"] = port_hooks.triage(row, {"event": dict(candidate="sdk.hook")})
        port_hooks.bind_helper_effects(row)
        info = row["triage"][root]
        self.assertEqual(info["effect_helper_review"], "incomplete")
        self.assertNotIn("effect_candidates", info)

    def test_triage_separates_release_defaults_from_review_and_live_proof(self):
        hooks = [dict(owner="demo/" + owner, method="apply()V", targets=["event"], phase="play")
                 for owner in ("On", "Off", "Overlap", "Ordinary", "Client", "Stale", "Mixed")]
        hooks[4]["client_only"] = True
        hooks.extend([dict(hooks[1], phase="load", method="setup()V"),
                      dict(hooks[-1], targets=["event", "other"], phase="load")])
        row = dict(port="mods/test", hooks=hooks, registrations=[],
                   modules={"demo/On": dict(category="tools"), "demo/Off": dict(enabledByDefault=False),
                            "demo/Overlap": dict(antiOverlap=["another"]), "demo/Mixed": dict()},
                   actions={"demo/On.apply()V": dict(scenarios=["apply"]), "demo/Off.apply()V": dict(review="flag"),
                            "demo/Stale.apply()V": dict(scenarios=["missing"])},
                   stale=["demo/Stale.apply()V: missing test"])
        sites = row["triage"] = port_hooks.triage(row, {"event": dict(candidate="sdk.use")})
        self.assertEqual(port_hooks.triage_counts(row), {
            "default_on/linked": 1, "disabled/review_only": 1, "conditional/unobserved": 1,
            "unknown/unobserved": 1, "client_only/unobserved": 1, "load/unobserved": 1,
            "unknown/stale": 1, "ambiguous/unobserved": 1})
        self.assertEqual(sites["demo/Mixed.apply()V"]["sdk_review"], "ambiguous")
        self.assertEqual(sites["demo/On.apply()V"]["operations"], ["sdk.use"])
        old = dict(port=row["port"], hooks=[hooks[0]], registrations=[],
                   triage={"demo/On.apply()V": dict(activity="disabled", evidence="unobserved")})
        port_hooks.select([row, old], ["triage:default_on/linked"])
        self.assertEqual(row["hooks"], old["hooks"])
        self.assertEqual(set(row["triage"]), {"demo/On.apply()V"})

    def test_candidate_names_do_not_create_reviewed_or_runnable_evidence(self):
        hooks = [dict(owner="demo/StoneBeetleHurtEvent", method=f"apply{index}()V",
                      kind=kind, targets=["event"], phase="play")
                 for index, kind in enumerate(["subscriber", "override", "mixin", "subscriber", "override"])]
        hooks[1]["targets"].append("unmapped")
        hooks[2]["client_only"] = True
        hooks[3]["owner"] = "demo/StoneBeetleModule"
        actions = {port_actions.key(hooks[4]): dict(scenarios=["removed"])}
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            port = root / "mods" / "demo"
            port.mkdir(parents=True)
            tests = root / "tests"
            (tests / "scenarios").mkdir(parents=True)
            for name in ["demo-stone-beetle-defense", "w1-demo-stone-beetle", "other-stone-beetle",
                         "demo-stone-beetles", "demo-stone-roll", "demo-stone-beetle.BAD"]:
                (tests / "scenarios" / (name + ".txt")).touch()
            row = dict(port=str(port), hooks=hooks, registrations=[], actions=actions,
                       modules={hooks[3]["owner"]: dict(enabledByDefault=False)},
                       stale=[port_actions.key(hooks[4]) + ": missing scenario"])
            with patch.object(port_actions, "TESTS", tests):
                row["triage"] = sites = port_hooks.triage(row, {"event": dict(candidate="sdk.hurt")})
        first = sites[port_actions.key(hooks[0])]
        self.assertEqual(first["name_only_scenarios"], ["demo-stone-beetle-defense", "w1-demo-stone-beetle"])
        self.assertEqual((first["activity"], first["evidence"]), ("unknown", "unobserved"))
        for hook in hooks[1:]:
            self.assertNotIn("name_only_scenarios", sites[port_actions.key(hook)])
        self.assertEqual(sites[port_actions.key(hooks[3])]["module"], {"enabledByDefault": False})
        self.assertNotIn("scenarios", sites[port_actions.key(hooks[4])])
        self.assertEqual(sites[port_actions.key(hooks[1])]["sdk_review"], "ambiguous")
        with self.assertRaisesRegex(ValueError, "no reviewed handler"):
            port_hooks.select([row], ["scenario:demo-stone-beetle-defense"])

    def test_native_operations_are_exact_reviewed_calls_not_event_class_defaults(self):
        event = "net/neoforged/neoforge/event/entity/living/LivingIncomingDamageEvent"
        shield = dict(owner="demo/Shield", method=f"onHit(L{event};)V", targets=[event],
                      kind="subscriber", client_only=False)
        other = dict(shield, owner="demo/Other")
        changed = dict(shield, method=f"onHit(L{event};I)V")
        site = port_actions.key(shield)
        native = "moddedmc:equipment.on_blocking_hurt"
        generic = "moddedmc:mob_ai.on_hurt"
        action = dict(rust="src/equipment.rs", scenarios=["guard"], review="Block incoming damage",
                      native_operation=native)
        aliases = port_hooks.aliases()
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            port = root / "mods/demo"
            tests = root / "tests"
            (tests / "scenarios").mkdir(parents=True)
            (tests / "scenarios/guard.txt").touch()
            (port / "src").mkdir(parents=True)
            rust = port / action["rust"]
            rust.write_text("equipment.on_blocking_hurt(reg, shield, blocked)?;", encoding="utf-8")

            def current(rule=action, hooks=(shield, other, changed)):
                (port / "hook-checks.json").write_text(json.dumps({site: rule}), encoding="utf-8")
                row = dict(port=str(port), hooks=list(hooks), registrations=[])
                with patch.object(port_actions, "TESTS", tests):
                    port_actions.bind(row)
                    row["triage"] = port_hooks.triage(row, aliases)
                return row

            row = current()
            self.assertNotIn("stale", row)
            self.assertEqual(row["triage"][site]["operations"], [generic])
            self.assertEqual(row["triage"][site]["native_operation"], native)
            self.assertEqual(row["triage"][port_actions.key(other)]["evidence"], "unobserved")
            ranking = port_hooks.rank([dict(row, review=[], nested=[])])
            self.assertEqual([(r["candidate"], r["methods"]) for r in ranking["candidates"]], [(generic, 2)])
            reviewed, = ranking["reviewed_operations"]
            self.assertEqual((reviewed["native_operation"], reviewed["methods"]), (native, 1))
            previous = dict(port=str(port), hooks=[shield, other], registrations=[])
            port_hooks.select([row, previous], ["native:" + native])
            self.assertEqual((row["hooks"], previous["hooks"]), ([shield], [shield]))
            row = current()
            port_hooks.select([row], [generic])
            self.assertEqual(row["hooks"], [other, changed])
            changed_only = current(hooks=[changed])
            self.assertIn("handler not found", changed_only["stale"][0])
            with self.assertRaisesRegex(ValueError, "no reviewed handler"):
                port_hooks.select([changed_only], ["native:" + native])

            for invalid in (dict(action, native_operation="moddedmc:../../outside.fn"),
                            dict(action, native_operation=None), dict(action, scenarios=[]),
                            {k: v for k, v in action.items() if k != "rust"}):
                with self.assertRaisesRegex(ValueError, "native_operation"):
                    current(invalid)
            wrong = current(dict(action, native_operation="moddedmc:mobs.on_blocking_hurt"))
            self.assertIn("no installed SDK method", wrong["stale"][0])
            rust.write_text('/* /* nested */ eq.on_blocking_hurt(); */\n'
                            'let s = ".on_blocking_hurt("; // x.on_blocking_hurt();', encoding="utf-8")
            stale = current()
            self.assertIn("no call", stale["stale"][0])
            self.assertEqual(stale["triage"][site]["evidence"], "stale")
            self.assertNotIn("native_operation", stale["triage"][site])
            for pattern in ["native:" + native, "scenario:guard"]:
                with self.assertRaisesRegex(ValueError, "no reviewed handler"):
                    port_hooks.select([current()], [pattern])

    def test_reviewed_inferred_and_generic_operations_have_the_same_priority_in_rank_and_select(self):
        event = NEO + "$RightClickItem"
        generic = port_hooks.aliases()[event]["candidate"]
        ray = "moddedmc:native_item_use.on_use"
        native = "moddedmc:interaction.on_pre_use_on_block"
        hooks = [dict(owner="demo/" + owner, method="use()V", kind="subscriber",
                      targets=[event], client_only=False)
                 for owner in ("Reviewed", "Inferred", "Generic")]
        sites = list(map(port_actions.key, hooks))

        def release():
            evidence = {
                sites[0]: dict(activity="unknown", evidence="linked", native_operation=native,
                               item_ray={"fluid": "NONE"}, operations=[ray]),
                sites[1]: dict(activity="unknown", evidence="unobserved",
                               item_ray={"fluid": "NONE"}, operations=[ray]),
                sites[2]: dict(activity="unknown", evidence="unobserved", operations=[generic]),
            }
            return dict(port="mods/demo", hooks=list(hooks), triage=evidence, registrations=[],
                        review=[], nested=[])

        ranking = port_hooks.rank([release()])
        self.assertEqual([(r["native_operation"], r["methods"]) for r in ranking["reviewed_operations"]],
                         [(native, 1)])
        self.assertEqual({r["candidate"]: r["methods"] for r in ranking["candidates"]},
                         {ray: 1, generic: 1})
        for candidate, hook in zip((native, ray, generic), hooks, strict=True):
            row = release()
            port_hooks.select([row], [candidate])
            self.assertEqual(row["hooks"], [hook])

    def test_summary_distinguishes_body_effects_from_name_hints(self):
        event = NEO + "$RightClickItem"
        hook = dict(owner="demo/DustMite", method="use()V", kind="subscriber",
                    targets=[event], client_only=False)
        row = dict(port="mods/demo", hooks=[hook], registrations=[], review=[], nested=[],
                   modules={}, config={})
        site = port_actions.key(hook)
        row["triage"] = port_hooks.triage(row, port_hooks.aliases())
        row["triage"][site].update(name_only_scenarios=["demo-dust-mite-interaction"],
                                  effect_candidates=["moddedmc:interaction.add_exhaustion"])
        result = dict(port_hooks.rank([row]), releases=[row], selection=["demo/DustMite"])
        out = StringIO()
        with redirect_stdout(out):
            port_hooks.summary(result, 8)
        text = out.getvalue()
        self.assertIn("Name matches only: demo-dust-mite-interaction", text)
        self.assertIn("SDK body effects (check guards): moddedmc:interaction.add_exhaustion", text)
        self.assertIn("unknown/unobserved", text)

    def test_shared_register_operation_needs_the_correct_abi_lookup(self):
        aliases = port_hooks.aliases()
        base = "net/minecraftforge/event/village/"
        villager = aliases[base + "VillagerTradesEvent"]["candidate"]
        wandering = aliases[base + "WandererTradesEvent"]["candidate"]
        self.assertEqual(villager, "moddedmc:villager_trades.register")
        self.assertEqual(wandering, "moddedmc:wandering_trades.register")
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "src").mkdir()
            (root / "src/trades.rs").write_text("villager_trades::require()?.register(reg, &offer)?;"
                                               " // wandering_trades::require()")
            action = dict(rust="src/trades.rs", scenarios=["offer"], native_operation=villager)
            self.assertIsNone(port_actions.operation_evidence(action, root, {}, "handler"))
            action["native_operation"] = wandering
            self.assertIn("no lookup", port_actions.operation_evidence(action, root, {}, "handler"))

    def test_reviewed_selectors_cover_previous_release_without_crossing_ports(self):
        hook = dict(owner="demo/Handler", method="apply()V", targets=[])
        other = dict(hook, method="apply(I)V")
        site = port_actions.key(hook)
        action = dict(mechanic=dict(heading="Mod", label="Seat passengers"),
                      rust="src/seats.rs", scenarios=["sit"])

        def rows():
            def release(port):
                return dict(port=port, hooks=[hook, other], registrations=[])
            return [dict(release("mods/demo"), actions={site: action}),
                    release("mods/demo"), release("mods/other")]

        for pattern in ["mechanic:Mod/Seat*", "rust:demo/src/seats.rs", "scenario:sit"]:
            selected = rows()
            port_hooks.select(selected, [pattern])
            self.assertEqual([r["hooks"] for r in selected], [[hook], [hook], []])
        with self.assertRaisesRegex(ValueError, "scenario:typo"):
            port_hooks.select(rows(), ["scenario:sit", "scenario:typo"])


class HookTest(JavaFixture):
    def test_helper_effect_reader_resolves_static_and_private_not_virtual_calls(self):
        sources = dict(SOURCES)
        sources.update({
            "net/minecraft/server/level/ServerPlayer": """public class ServerPlayer {
                public void clearFire() {}
                public void causeFoodExhaustion(float amount) {}
            }""",
            "net/minecraftforge/eventbus/api/IEventBus": """
                public interface IEventBus {
                    <T> void addListener(java.util.function.Consumer<T> callback);
                    <T> void addListener(java.util.function.Consumer<T> callback, String note);
                    void register(Object listener);
                }""",
            "demo/EffectLeaf": """public class EffectLeaf {
                static void clear(net.minecraft.server.level.ServerPlayer player) {
                    player.clearFire();
                }
                void unrelated(net.minecraft.server.level.ServerPlayer player) {
                    player.causeFoodExhaustion(1.0f);
                }
            }""",
            "demo/EffectHook": """
                import net.neoforged.bus.api.SubscribeEvent;
                import net.neoforged.neoforge.event.entity.player.PlayerInteractEvent.RightClickBlock;
                import net.minecraft.server.level.ServerPlayer;
                class EffectHook {
                    @SubscribeEvent(receiveCanceled=false) public void apply(RightClickBlock event) {
                        exact(new ServerPlayer());
                        new EffectLeaf().unrelated(new ServerPlayer());
                    }
                    private void exact(ServerPlayer player) { EffectLeaf.clear(player); }
                    static void listener(String text) { EffectLeaf.clear(new ServerPlayer()); }
                    void setup() {
                        net.fabricmc.fabric.api.event.player.UseBlockCallback.EVENT.register(EffectHook::listener);
                    }
                    static void commands(net.minecraftforge.event.RegisterCommandsEvent event) {
                        EffectLeaf.clear(new ServerPlayer());
                    }
                    void trailing(net.minecraftforge.eventbus.api.IEventBus bus, String note) {
                        bus.addListener(EffectHook::commands, note);
                    }
                    void captured(String note) {
                        net.fabricmc.fabric.api.event.player.UseBlockCallback.EVENT.register(text -> {
                            if (note.equals(text)) EffectLeaf.clear(new ServerPlayer());
                        });
                    }
                }""",
        })
        self.compile_fixture(sources)
        jar = self.root / "helper-effects.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("Effect*.class"):
                archive.write(path, "demo/" + path.name)
        row, = port_hooks.report([dict(port="demo", jar=str(jar))])["releases"]
        site = ("demo/EffectHook.apply("
                "Lnet/neoforged/neoforge/event/entity/player/PlayerInteractEvent$RightClickBlock;)V")
        info = row["triage"][site]
        self.assertEqual(info["effect_candidates"], ["moddedmc:mobs.set_on_fire"])
        self.assertEqual(info["effect_helper_paths"]["moddedmc:mobs.set_on_fire"]["via"], [
            "demo/EffectHook.exact(Lnet/minecraft/server/level/ServerPlayer;)V",
            "demo/EffectLeaf.clear(Lnet/minecraft/server/level/ServerPlayer;)V",
        ])
        self.assertEqual(info["evidence"], "unobserved")
        setup = "demo/EffectHook.setup()V"
        registered, = row["triage"][setup]["listener_effects"]
        self.assertEqual(registered["target"], FABRIC + ".EVENT")
        self.assertEqual(registered["paths"]["moddedmc:mobs.set_on_fire"]["via"], [
            "demo/EffectHook.listener(Ljava/lang/String;)V",
            "demo/EffectLeaf.clear(Lnet/minecraft/server/level/ServerPlayer;)V",
        ])
        self.assertNotIn("effect_candidates", row["triage"][setup])
        # The legacy registration hints stay visible; neither an intervening
        # load/non-final callback nor a captured receiver is a stronger proof.
        trailing = "demo/EffectHook.trailing(Lnet/minecraftforge/eventbus/api/IEventBus;Ljava/lang/String;)V"
        captured = "demo/EffectHook.captured(Ljava/lang/String;)V"
        for uncertain in (trailing, captured):
            self.assertIn(uncertain, row["triage"])
            self.assertNotIn("listener_effects", row["triage"][uncertain])
        # Filtering by a body-effect hint must not create a new hook declaration.
        port_hooks.select([row], ["moddedmc:mobs.set_on_fire"])
        self.assertEqual(set(port_actions.key(hook) for hook in row["hooks"]), {site, setup})

    def test_raw_static_owner_cannot_alias_virtual_dispatch_proof(self):
        row = dict(owners={"demo/Root", "virtual:demo/Helper", "demo/Helper"},
                   sides={}, review=[], effect_shadowed=set(), modules={})
        # Raw static and speculative virtual symbols occupy separate lists;
        # the colon is part of the opaque legal JVM owner, not a proof tag.
        port_hooks.record_effect_access(row, "demo/Root", [], {
            "effect_access": {"call()V": ["virtual:demo/Helper.call()V"]}, "methods": [],
        })
        port_hooks.record_effect_access(row, "demo/Helper", [], {
            "effect_access": {"call()V": ["net/minecraft/class_3222.method_5646()V"]},
            "effect_final": {"call()V": "final_method"}, "methods": [],
        })
        got, partial = port_hooks.trace_helper_effects(
            row["_effect_access"], row, "demo/Root.call()V", finals=row["_effect_final"])
        self.assertEqual(got, {})
        self.assertFalse(partial)

    def test_helper_effect_virtual_dispatch_requires_exact_final_declaration(self):
        self.compile_fixture({
            "net/neoforged/bus/api/SubscribeEvent": """
                @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
                public @interface SubscribeEvent { boolean receiveCanceled() default false; }""",
            "net/neoforged/neoforge/event/entity/player/PlayerInteractEvent": """
                public class PlayerInteractEvent {
                    public static class RightClickBlock {} }""",
            "net/minecraft/server/level/ServerPlayer": """
                public class ServerPlayer { public void clearFire() {} }""",
            "demo/FinalLeaf": """
                import net.minecraft.server.level.ServerPlayer;
                final class FinalLeaf { public void touch(ServerPlayer p) { p.clearFire(); } }""",
            "demo/FinalMethod": """
                import net.minecraft.server.level.ServerPlayer;
                class FinalMethod {
                    public final void touch(ServerPlayer p) { p.clearFire(); }
                    public void other(ServerPlayer p) { p.clearFire(); }
                }""",
            "demo/OpenLeaf": """
                import net.minecraft.server.level.ServerPlayer;
                class OpenLeaf { public void touch(ServerPlayer p) { p.clearFire(); } }""",
            "demo/FinalHook": """
                import net.neoforged.bus.api.SubscribeEvent;
                import net.neoforged.neoforge.event.entity.player.PlayerInteractEvent.RightClickBlock;
                import net.minecraft.server.level.ServerPlayer;
                class FinalHook {
                    @SubscribeEvent public void owner(RightClickBlock event) {
                        new FinalLeaf().touch(new ServerPlayer());
                    }
                    @SubscribeEvent public void method(RightClickBlock event) {
                        new FinalMethod().touch(new ServerPlayer());
                    }
                    @SubscribeEvent public void dynamic(RightClickBlock event) {
                        new OpenLeaf().touch(new ServerPlayer());
                    }
                }""",
        })
        for variant in ("normal", "shadowed", "duplicate"):
            with self.subTest(variant=variant):
                jar = self.root / f"final-helper-{variant}.jar"
                with zipfile.ZipFile(jar, "w") as archive:
                    for path in (self.root / "demo").glob("*.class"):
                        if variant == "duplicate" and path.name == "FinalMethod.class":
                            # Keep the constant-pool shape but make two declared methods
                            # share the same name and descriptor with differing final flags.
                            data = path.read_bytes()
                            self.assertEqual(data.count(b"\x00\x05other"), 1)
                            archive.writestr("demo/" + path.name,
                                             data.replace(b"\x00\x05other", b"\x00\x05touch"))
                        else:
                            archive.write(path, "demo/" + path.name)
                    if variant == "shadowed":
                        archive.write(self.root / "demo/FinalLeaf.class",
                                      "META-INF/versions/21/demo/FinalLeaf.class")
                row, = port_hooks.report([dict(port="demo", jar=str(jar))])["releases"]
                sig = "(Lnet/neoforged/neoforge/event/entity/player/PlayerInteractEvent$RightClickBlock;)V"
                for member, owner in (("owner", "FinalLeaf"), ("method", "FinalMethod")):
                    info = row["triage"]["demo/FinalHook." + member + sig]
                    if ((variant == "shadowed" and member == "owner")
                            or (variant == "duplicate" and member == "method")):
                        self.assertNotIn("effect_candidates", info)
                        continue
                    path = "demo/" + owner + ".touch(Lnet/minecraft/server/level/ServerPlayer;)V"
                    exact = info["effect_helper_paths"]["moddedmc:mobs.set_on_fire"]
                    self.assertEqual(exact["via"], [path])
                    self.assertEqual(exact["final_dispatch"], [dict(method=path, proof="final_class" if member == "owner" else "final_method")])
                self.assertNotIn("effect_candidates", row["triage"]["demo/FinalHook.dynamic" + sig])

    def test_override_contract_binds_only_the_exact_parent_and_signature(self):
        self.compile_fixture({
            "demo/Wait": "public abstract class Wait { protected abstract boolean matches(int count); }",
            "demo/Limit": """public class Limit extends Wait {
                protected boolean matches(int count) { return count > 3; }
                public boolean matches(long count) { return true; }
            }""",
            "demo/Other": """public class Other {
                public boolean matches(int count) { return true; }
                public Wait make() { return new Limit(); }
            }""",
        })
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("*.class"):
                archive.write(path, "demo/" + path.name)
        entries = [dict(port=str(self.root), jar=str(jar))]
        site = "demo/Limit.matches(I)Z"
        contract = "demo/Wait.matches(I)Z"
        catalog = {contract: dict(kind="override", candidate="test:checks.register", review="Test the boundary.")}
        (self.root / "hook-checks.json").write_text(json.dumps({
            site: dict(review="Count the cargo.", mechanic=["Train", "Cargo"], scenarios=["cargo"])}))
        tests = self.root / "tests"
        (tests / "scenarios").mkdir(parents=True)
        (tests / "scenarios/cargo.txt").touch()
        docs = self.root / "docs"
        docs.mkdir()
        checklist = docs / "MECHANICS.md"
        checklist.write_text("## Train\n- [ ] Cargo\n")
        output = dict(family="factory", sources={"limit": "demo/Limit.class", "other": "demo/Other.class"})
        with patch.object(port_actions, "TESTS", tests), patch.object(port_hooks, "aliases", return_value=catalog):
            row, = port_hooks.report(entries)["releases"]
            hook, = row["hooks"]
            self.assertEqual(port_actions.key(hook), site)
            self.assertEqual(hook["targets"], [contract])
            task = row["triage"][site]
            self.assertEqual((task["kinds"], task["targets"]), (["override"], [contract]))
            self.assertEqual(task["operations"], ["test:checks.register"])
            self.assertEqual(task["mechanic"]["line"], 2)
            self.assertFalse(task["mechanic"]["checked"])
            self.assertEqual(task["scenarios"], ["cargo"])
            port_plan.factory_checks([output], row)
            checks = output["checks"]
            self.assertEqual(checks["limit"]["status"], "linked")
            self.assertEqual(checks["limit"]["mechanic"]["line"], 2)
            self.assertFalse(checks["limit"]["mechanic"]["checked"])
            self.assertEqual(checks["other"]["status"], "unobserved")
            # A partially known target list still needs review, even if the
            # known targets happen to have a single alias between them.
            native = "moddedmc:mob_ai.on_hurt"
            with (patch.dict(task, native_operation=native),
                  patch.dict(row["actions"][site], native_operation=native)):
                # An already validated name refines a positive exact link,
                # not a partial, mixed, or otherwise unusable mapping.
                port_plan.factory_checks([output], row)
                self.assertEqual(output["checks"]["limit"]["sdk"], [native])
                self.assertEqual(output["checks"]["limit"]["status"], "linked")
                self.assertEqual(output["checks"]["limit"]["scenarios"], ["cargo"])
                for fields, status in [
                    ({"sdk_review": "ambiguous"}, "ambiguous"),
                    ({"kinds": ["override", "subscriber"]}, "ambiguous"),
                    ({"activity": "disabled"}, "disabled"),
                    ({"activity": "client_only"}, "client_only"),
                    ({"activity": "load"}, "load"),
                    ({"evidence": "stale"}, "stale"),
                    ({"evidence": "unobserved"}, "unlinked"),
                ]:
                    with self.subTest(fields=fields), patch.dict(task, fields):
                        port_plan.factory_checks([output], row)
                        self.assertEqual(output["checks"]["limit"]["status"], status)
                        self.assertNotIn(native, output["checks"]["limit"]["sdk"])
                        self.assertNotIn("native_operation", output["checks"]["limit"])
                        self.assertNotIn("scenarios", output["checks"]["limit"])
                with patch.dict(row["modules"], {hook["owner"]: {"enabledByDefault": False}}):
                    port_plan.factory_checks([output], row)
                    self.assertEqual(output["checks"]["limit"]["status"], "unlinked")
                    self.assertEqual(output["checks"]["limit"]["module_default"], "disabled")
                    self.assertNotIn("scenarios", output["checks"]["limit"])
                with patch.dict(row["actions"][site], native_operation="moddedmc:other.hook"):
                    port_plan.factory_checks([output], row)
                    self.assertEqual(output["checks"]["limit"]["status"], "unlinked")
                    self.assertNotIn("scenarios", output["checks"]["limit"])
                with patch.dict(row["actions"][site], scenarios=[]):
                    port_plan.factory_checks([output], row)
                    self.assertEqual(output["checks"]["limit"]["status"], "unlinked")
                    self.assertNotIn("native_operation", output["checks"]["limit"])
                    self.assertNotIn("scenarios", output["checks"]["limit"])
            with patch.dict(task, evidence="stale"):
                port_plan.factory_checks([output], row)
                self.assertEqual(output["checks"]["limit"]["status"], "stale")
                self.assertNotIn("scenarios", output["checks"]["limit"])
            hook["client_only"] = True
            port_plan.factory_checks([output], row)
            self.assertEqual(output["checks"]["limit"]["status"], "client_only")
            row["hooks"].append(dict(hook, method="other()Z"))
            port_plan.factory_checks([output], row)
            self.assertEqual(output["checks"]["limit"]["status"], "ambiguous")
            checklist.write_text("## Train\n- [x] Cargo\n- [ ] Cargo\n")
            port_actions.bind(row)
            self.assertIn("ambiguous mechanic", row["stale"][0])

    def test_zeta_update_follows_helpers_lambdas_and_removed_field_writes(self):
        zeta = "org/violetmoon/zeta/"
        event = zeta + "event/play/entity/player/ZRightClickBlock"
        sources = {
            zeta + "module/ZetaLoadModule": "public @interface ZetaLoadModule { boolean clientReplacement() default false; }",
            zeta + "config/Config": "public @interface Config { String name(); }",
            zeta + "event/bus/PlayEvent": "public @interface PlayEvent { int priority() default 0; }",
            zeta + "event/bus/LoadEvent": "public @interface LoadEvent {}",
            event: "public class ZRightClickBlock {}",
            "other/PlayEvent": "public @interface PlayEvent {}",
            "demo/Helpers": """class Helpers {
                static int limit;
                static int changed() { return VALUE; }
                static int changed(int i) { return i; }
                static int via() { return changed(); }
                static void configure() { WRITE }
            }""",
            "demo/Actions": """
                import org.violetmoon.zeta.event.bus.*;
                import org.violetmoon.zeta.event.play.entity.player.ZRightClickBlock;
                import org.violetmoon.zeta.module.ZetaLoadModule;
                @ZetaLoadModule class Actions {
                    @PlayEvent(priority=2) void click(ZRightClickBlock e) { Helpers.via(); }
                    @PlayEvent void other(ZRightClickBlock e) { Helpers.changed(0); }
                    @PlayEvent void test(ZRightClickBlock e) { Runnable r = Helpers::changed; }
                    @PlayEvent void limit(ZRightClickBlock e) { int a = Helpers.limit; }
                    @LoadEvent void setup(String e) {}
                    @other.PlayEvent void unrelated(String e) {}
                    @PlayEvent void invalid() {}
                }
                @ZetaLoadModule(clientReplacement=true) class Client {
                    @org.violetmoon.zeta.config.Config(name="LABEL") boolean enabled;
                    @PlayEvent void render(ZRightClickBlock e) {}
                }""",
        }

        def release(name, value, write):
            self.compile_fixture({k: v.replace("VALUE", value).replace("WRITE", write).replace("LABEL", name)
                                  for k, v in sources.items()})
            jar = self.root / (name + ".jar")
            with zipfile.ZipFile(jar, "w") as archive:
                for path in (self.root / "demo").glob("*.class"):
                    archive.write(path, "demo/" + path.name)
            return str(jar)

        old = release("old", "1", "limit = 2;")
        new = release("new", "2", "")
        entries = [dict(port=str(self.root), jar=new, against=old)]
        handler = f"demo/Actions.click(L{event};)V"
        policy = self.root / "hook-checks.json"
        policy.write_text(json.dumps({handler: dict(review="test", scenarios=["click"])}))
        (self.root / "scenarios").mkdir()
        (self.root / "scenarios/click.txt").touch()
        data = port_batch.scan(entries, set(), methods=True, allow_new=True)
        with patch.object(port_actions, "TESTS", self.root):
            report = port_hooks.report(entries, comparisons=data["releases"])
        row, = report["releases"]
        self.assertNotIn("stale", row)
        self.assertEqual(row["modules"]["demo/Client"]["clientReplacement"], True)
        self.assertEqual(row["config"]["demo/Client"]["enabled:Z"]["name"], "new")
        self.assertEqual(row["changes"]["config"], ["demo/Client"])
        self.assertEqual(row["triage"][handler]["activity"], "default_on")
        self.assertEqual(row["triage"][handler]["evidence"], "linked")
        self.assertEqual(row["triage"][f"demo/Client.render(L{event};)V"]["activity"], "client_only")
        with patch.object(port_actions, "TESTS", self.root), patch("builtins.print") as output:
            self.assertEqual(port_batch.main([new, "--port-dir", str(self.root), "--hooks", "--json",
                                              "--select", "triage:default_on/linked"]), 0)
        selected, = json.loads(output.call_args.args[0])["releases"]
        self.assertEqual(list(selected["triage"]), [handler])
        self.assertEqual(list(selected["actions"]), [handler])
        self.assertFalse(row["changes"]["added"] or row["changes"]["removed"])
        self.assertEqual(report["totals"]["play"], 6)
        self.assertEqual(report["totals"]["client_only"], 1)
        self.assertEqual(report["totals"]["unresolved"], 1)
        self.assertEqual(report["load_targets"][0]["target"], "java/lang/String")
        self.assertEqual(report["candidates"][0]["methods"], 4)
        impact = row["changes"]["impact"]
        self.assertEqual(impact["scenarios"], ["click"])
        affected = {h["handler"].split("(")[0]: h["path"] for h in impact["handlers"]}
        self.assertEqual(set(affected), {"demo/Actions.click", "demo/Actions.test", "demo/Actions.limit", "demo/Client.render"})
        self.assertEqual(affected["demo/Actions.click"], [handler, "demo/Helpers.via()I", "demo/Helpers.changed()I"])
        self.assertEqual(affected["demo/Actions.limit"][-1], "demo/Helpers.configure()V")

    def test_mixed_pack_and_changed_side(self):
        self.compile_fixture(SOURCES)

        def release(name, classes, side):
            jar = self.root / (name + ".jar")
            with zipfile.ZipFile(jar, "w") as archive:
                for stem in classes:
                    path = "demo/" + stem + ".class"
                    archive.write(self.root / path, path)
                # The config can come after the mixin class.
                archive.writestr("demo.mixins.json", json.dumps({"package": "demo", side: ["Logic"]}))
                archive.writestr("META-INF/neoforge.mods.toml", "demo")
                archive.writestr("lib/nested.jar", b"ignored")
            return str(jar)

        old = release("old", ["Logic", "Handlers"], "client")
        new = release("new", ["Logic", "Handlers"], "mixins")
        extra = release("library", ["Handlers"], "mixins")
        result = port_hooks.report([dict(port="mods/demo", jar=new, against=old),
                                    dict(port="mods\\demo", jar=extra), dict(port="mods/second", jar=extra)])
        first, *_ = result["releases"]
        self.assertEqual(first["nested"], ["lib/nested.jar"])
        self.assertEqual(first["loaders"], ["neoforge"])
        mixin, = [h for h in first["hooks"] if h["kind"] == "mixin"]
        self.assertEqual(mixin["targets"], ["demo/Block.tick", "java/lang/String.tick"])
        self.assertEqual(mixin["mixin"]["priority"], 890)
        self.assertEqual(mixin["annotation"]["method"], ["tick(I)V", "tick()V"])
        self.assertIs(mixin["annotation"]["cancellable"], True)
        self.assertIs(mixin["annotation"]["remap"], False)
        self.assertEqual(mixin["annotation"]["at"][0]["ordinal"], 2)
        self.assertEqual(mixin["calls"], ["java/lang/Math.abs(I)I"])
        self.assertTrue(first["changes"]["removed"][0]["client_only"])
        self.assertFalse(first["changes"]["added"][0]["client_only"])
        self.assertEqual(len(first["changes"]["added"]), 1)
        block, = [group for group in result["candidates"] if group["candidate"] == CANDIDATE]
        self.assertEqual(block["ports"], {"mods/demo": 2, "mods/second": 2})
        self.assertEqual(block["targets"], sorted([NEO + "$RightClickBlock", FABRIC + ".EVENT"]))
        self.assertIn("cancellation", block["review"])
        targets = {row["target"] for row in result["targets"]}
        self.assertIn("net/minecraftforge/event/RegisterCommandsEvent", targets)
        self.assertFalse(any("client" in key or key == "java/lang/String" for key in targets))
        self.assertEqual(result["totals"]["unresolved"], 6)
        self.assertEqual(result["totals"]["client_only"], 3)
        self.assertIn("demo/Block.tick", {row["target"] for row in result["unmapped"]})
        self.assertEqual(result["registration_shapes"][0]["methods"], 2)
        port_hooks.select(result["releases"], [CANDIDATE])
        selected = port_hooks.rank(result["releases"])
        self.assertEqual(selected["candidates"], [block])
        self.assertFalse(selected["unmapped"])
        self.assertFalse(selected["registration_shapes"])

    def test_corpus_verifies_the_cached_file_and_accounts_for_missing_releases(self):
        jar = self.root / "sample.jar"
        jar.write_bytes(b"data")
        digest = hashlib.sha512(b"data").hexdigest()
        manifest = self.root / "index.tsv"
        manifest.write_text(f"file\tslug\tsha512\nsample.jar\tdemo\t{digest}\nsecond.jar\textra\t{digest}\n")
        rows, missing = port_hooks.corpus_entries(manifest, self.root)
        self.assertEqual(rows, [dict(jar=str(jar), port="demo")])
        self.assertEqual(missing, ["extra"])
        jar.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "checksum"):
            port_hooks.corpus_entries(manifest, self.root)
        manifest.write_text(f"file\tslug\tsha512\n../sample.jar\tdemo\t{digest}\n")
        with self.assertRaisesRegex(ValueError, "invalid frozen"):
            port_hooks.corpus_entries(manifest, self.root)

    def test_candidate_calls_exist_in_the_public_interface(self):
        abi = (Path(__file__).resolve().parents[1] / "api/src/abi.rs").read_text(encoding="utf-8")
        for candidate in {group["candidate"] for group in port_hooks.aliases().values()}:
            key, function = candidate.split(".")
            if not key.startswith("moddedmc:"):
                service = key.replace(":", "_")
                source = Path(__file__).resolve().parents[1] / f"api/src/services/{service}.rs"
                code = source.read_text(encoding="utf-8")
                self.assertIn(f'pub const NAME: &str = "{key}"', code)
                self.assertRegex(code, rf"pub fn {function}\(")
                continue
            self.assertIn(f'"{key}"', abi)
            name = "".join(word.capitalize() for word in key.split(":")[1].split("_"))
            tables = re.findall(r"pub struct " + name + r"V\d+ \{(.*?)\n\}", abi, re.S)
            self.assertTrue(any("pub " + function + ":" in table for table in tables), candidate)


if __name__ == "__main__":
    unittest.main()


class GroundRouteTest(unittest.TestCase):
    def test_forge_drop_requires_an_item_entity_read_of_the_exact_bound_holder(self):
        e = "net/minecraft/world/entity/item/ItemEntity"
        stack = "net/minecraft/world/item/ItemStack"
        reg = "net/minecraftforge/registries/RegistryObject"
        item = "net/minecraft/world/item/Item"
        holder = ("demo/Items", "REAGENT", f"L{reg};")
        body = [
            ("STATIC",), ("LOAD", "0"),
            ("INVOKEVIRTUAL", e, "m_32055_", f"()L{stack};"),
            ("GETSTATIC", *holder),
            ("INVOKEVIRTUAL", reg, "get", "()Ljava/lang/Object;"),
            ("CHECKCAST", item),
            ("INVOKEVIRTUAL", stack, "m_150930_", f"(L{item};)Z"),
            ("IRETURN",),
        ]
        self.assertEqual(port_hooks.ground_item_reads(body), {holder})
        for wrong in (body[:2] + [("INVOKEVIRTUAL", "demo/Foreign", *body[2][2:])] + body[3:],
                      body[:4] + [("INVOKEVIRTUAL", reg, "get", "()Lother/Thing;")] + body[5:],
                      body[:5] + [("CHECKCAST", "other/Thing")] + body[6:]):
            self.assertFalse(port_hooks.ground_item_reads(wrong))

    def test_ground_module_emits_scoped_admission_using_sdk_item_route(self):
        spec = {"catalyst": ["example:b", "example:a"], "ordinary": ["example:c"]}
        rust = port_hooks.ground_module(spec).decode()
        self.assertIn('pub(crate) fn catalyst(', rust)
        self.assertLess(rust.index('"example:a"'), rust.index('"example:b"'))
        self.assertIn('ground.on_item_tick(registry, id, max_y_exclusive, tick)?;', rust)
        self.assertNotIn('world', rust)


class OfferAdmissionTest(unittest.TestCase):
    def test_only_direct_same_request_remainder_qualifies(self):
        stack = "Lnet/minecraft/world/item/ItemStack;"
        helper = ("INVOKESTATIC", "net/neoforged/neoforge/items/ItemHandlerHelper", "insertItemStacked",
                  f"(Lnet/neoforged/neoforge/items/IItemHandler;{stack}Z){stack}")
        port = [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"), helper, ("ARETURN",)]
        self.assertTrue(port_hooks.direct_remainder(port, f"({stack}Z){stack}"))
        for bad in (port[:-2] + [("INT", "0"), helper, ("ARETURN",)],
                    port[:-1] + [("POP",), ("LOAD", "1"), ("ARETURN",)],
                    port[:1] + [("LOAD", "0"), ("ARETURN",)] + port[1:],
                    port[:1] + [("NOP",)] + port[1:] + port[1:]):
            self.assertFalse(port_hooks.direct_remainder(bad, f"({stack}Z){stack}"))

    def test_generated_policy_calls_shared_settlement_free_adapter(self):
        rendered = port_hooks.offer_module({"machine_sample": "Whole", "receiver": "Prefix"})
        self.assertIn(b"machine_sample", rendered.lower())
        self.assertIn(b"OfferAdmission::Whole", rendered)
        self.assertIn(b"OfferAdmission::Prefix", rendered)
        self.assertNotIn(b"commit", rendered)

    def test_whole_quote_only_charges_after_full_source_and_destination(self):
        load = lambda n: ("LOAD", str(n))
        store = lambda n: ("STORE", str(n))
        full, take = ("INT", "1"), ("INT", "0")
        stack = port_hooks.STACK_TYPE
        quote = ("INVOKEINTERFACE", "demo/Storage", "take", f"(Ldemo/Filter;IZ){stack}")
        copy = ("INVOKEVIRTUAL", port_hooks.ITEM_STACK, "copy", f"(){stack}")
        code = [("INSTANCE",)] + [("NOP",)] * 9
        code += [load(1), load(2), load(3), port_hooks.STACK_COUNT, full, quote,
                 store(4), load(4), port_hooks.STACK_COUNT, load(3), port_hooks.STACK_COUNT,
                 ("IF_ICMPGE", "24"), take, store(5), ("GOTO", "53"),
                 load(6), load(4), copy, full, port_hooks.INSERT_STACKED,
                 store(7), load(7), port_hooks.STACK_EMPTY, ("IFNE", "36"), take, store(5), ("GOTO", "53"),
                 load(1), load(2), load(3), port_hooks.STACK_COUNT, take, quote,
                 store(8), load(6), load(8), take, port_hooks.INSERT_STACKED, ("POP",)] + [("NOP",)] * 5 + [("RETURN",)]
        self.assertTrue(port_hooks.whole_quoted_offer(code))
        for index, replacement in ((33, ("IFEQ", "36")), (39, load(9)), (44, load(9)), (28, take)):
            with self.subTest(index=index):
                changed = code.copy()
                changed[index] = replacement
                self.assertFalse(port_hooks.whole_quoted_offer(changed))


class WarmHookReaderProof(JavaFixture):
    REUSE_READER_PROCESS = False

    def test_warm_hook_reader_matches_cold_across_option_sets_and_recovers(self):
        self.compile_fixture(SOURCES)
        raw = (self.root / "demo/Handlers.class").read_bytes()
        frame = bytearray(struct.pack(">I", len(raw)) + raw)
        option_sets = [
            (),
            ("trace",),
            (*port_hooks.SPEC_SCALARS, "helper-effects",
             *(f"effect:{ref}" for ref in sorted(port_hooks.BODY_EFFECTS)), "trace"),
        ]
        self.assertGreater(len(option_sets[2]), 8)
        cold = [port_classfile.read_classes("ReadPortHooks", frame, *opts) for opts in option_sets]
        with patch.object(port_classfile.subprocess, "Popen", wraps=port_classfile.subprocess.Popen) as launches:
            with port_classfile.reuse_registration_process():
                warm = [port_classfile.read_classes("ReadPortHooks", frame, *opts) for opts in option_sets]
                self.assertEqual(warm, cold)
                self.assertEqual(launches.call_count, 1)
                oversized = bytearray(struct.pack(">I", (33 << 20)))
                with self.assertRaisesRegex(ValueError, "ReadPortHooks failed"):
                    port_classfile.read_classes("ReadPortHooks", oversized)
                recovered = port_classfile.read_classes("ReadPortHooks", frame, "trace")
                self.assertEqual(recovered, cold[1])
                self.assertEqual(launches.call_count, 2)
