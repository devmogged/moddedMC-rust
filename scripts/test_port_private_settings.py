"""Follow exact private helpers, never a polymorphic or nestmate call."""

import zipfile

import port_hooks
import port_plan
import port_settings
from port_test_fixture import JavaFixture


class PrivateSettingReadTest(JavaFixture):
    def test_exact_private_helper_chain_keeps_virtual_and_nestmate_paths_unobserved(self):
        zeta = "org/violetmoon/zeta/"
        event = zeta + "event/play/entity/player/ZRightClickBlock"
        self.compile_fixture({
            zeta + "module/ZetaLoadModule": "public @interface ZetaLoadModule {}",
            zeta + "config/Config": ("@java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME) "
                                    "public @interface Config {}"),
            zeta + "event/bus/PlayEvent": "public @interface PlayEvent {}",
            event: "public class ZRightClickBlock {}",
            "demo/Choices": """
                import org.violetmoon.zeta.module.ZetaLoadModule;
                import org.violetmoon.zeta.config.Config;
                import org.violetmoon.zeta.event.bus.PlayEvent;
                import org.violetmoon.zeta.event.play.entity.player.ZRightClickBlock;

                @ZetaLoadModule public class Choices {
                    @Config int bounces = 1;

                    @PlayEvent void viaPrivate(ZRightClickBlock event) { end(); }
                    @PlayEvent void viaVirtual(ZRightClickBlock event) { end(2); }
                    @PlayEvent void viaNestmate(ZRightClickBlock event) { new Nestmate().read(); }

                    private int end() { return limit(); }
                    private int limit() { return bounces; }
                    protected int end(int offset) { return bounces + offset; }

                    class Nestmate { private int read() { return bounces; } }
                }
                class OtherChoices extends Choices {
                    protected int end(int offset) { return offset; }
                }
            """,
        })
        jar = self.root / "example.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in sorted((self.root / "demo").glob("*.class")):
                archive.write(path, path.relative_to(self.root))
        row, = port_hooks.report([dict(port=str(self.root), jar=jar)])["releases"]
        private, virtual, nestmate = [f"demo/Choices.{name}(L{event};)V"
                                    for name in ("viaPrivate", "viaVirtual", "viaNestmate")]
        identity = "demo/Choices.bounces:I"
        self.assertEqual(row["triage"][private]["settings_reads"][identity]["via"],
                         ["demo/Choices.end()I", "demo/Choices.limit()I"])
        for site in (virtual, nestmate):
            self.assertNotIn("settings_reads", row["triage"][site])
        report = port_settings.scan(jar, expected=row["sha256"])
        selected = port_settings.select(report, {"owner": "demo/Choices", "literals": {"bounces": ["u8", 0, 255]}})
        self.assertEqual(selected["bounces"]["defaults"], [1])
        self.assertEqual(selected["bounces"]["declaring"], "demo/Choices")
        plan, = dict(port_plan.setting_read_plan(row, selected)).values()
        self.assertEqual(plan["native_fields"], {identity: "bounces"})
        self.assertEqual(plan["checks"], [])
        selected["bounces"]["declaring"] = "demo/OtherChoices"
        wrong, = dict(port_plan.setting_read_plan(row, selected)).values()
        self.assertEqual(wrong["native_fields"], {})
        self.assertFalse(wrong["settings_reads"][identity]["generated"])
