"""Owned periodic effect declarations are review candidates, not inferred native behavior."""

import unittest
import zipfile

import port_hooks
from port_test_fixture import JavaFixture

BASE = "net/minecraft/world/effect/MobEffect"
LIVING = "net/minecraft/world/entity/LivingEntity"
TICK = f"(L{LIVING};I)V"
TIMING = "(II)Z"
OPERATION = "moddedmc:effects.register_custom_effect"


class EffectContracts(JavaFixture):
    def test_only_exact_supported_1201_descriptors_are_named(self):
        catalog = port_hooks.aliases()
        for method, descriptor in [("applyEffectTick", TICK), ("m_6742_", TICK),
                                   ("isDurationEffectTick", TIMING), ("m_6584_", TIMING)]:
            self.assertEqual(catalog[f"{BASE}.{method}{descriptor}"]["candidate"], OPERATION)
        body = catalog[f"{BASE}.applyEffectTick{TICK}"]
        timing = catalog[f"{BASE}.isDurationEffectTick{TIMING}"]
        self.assertNotEqual(body["review"], timing["review"])
        self.assertNotIn(f"{BASE}.applyEffectTick(L{LIVING};J)V", catalog)
        self.assertNotIn(f"{BASE}.isDurationEffectTick(I)Z", catalog)

    def test_direct_declared_effect_hooks_do_not_cross_unverified_owners(self):
        living = LIVING.replace("/", ".")
        self.compile_fixture({
            LIVING: "public class LivingEntity {}",
            BASE: f"""public class MobEffect {{
                public void applyEffectTick({living} who, int amp) {{}}
                public void m_6742_({living} who, int amp) {{}}
                public boolean isDurationEffectTick(int left, int amp) {{ return true; }}
                public boolean m_6584_(int left, int amp) {{ return true; }}
            }}""",
            "demo/Named": f"""public class Named extends net.minecraft.world.effect.MobEffect {{
                static {{ if (true) throw new AssertionError("never initialize mod code"); }}
                public void applyEffectTick({living} who, int amp) {{}}
                public void applyEffectTick({living} who, long amp) {{}}
                public boolean isDurationEffectTick(int left, int amp) {{ return left == 1; }}
                public boolean isDurationEffectTick(int left) {{ return true; }}
            }}""",
            "demo/Remapped": f"""public class Remapped extends net.minecraft.world.effect.MobEffect {{
                public void m_6742_({living} who, int amp) {{}}
                public boolean m_6584_(int left, int amp) {{ return left == 1; }}
            }}""",
            "demo/Foreign": f"""public class Foreign {{
                public void applyEffectTick({living} who, int amp) {{}}
                public boolean isDurationEffectTick(int left, int amp) {{ return true; }}
                Object platform() {{ return new net.minecraft.world.effect.MobEffect(); }}
            }}""",
            "demo/Indirect": f"""public class Indirect extends Named {{
                public void applyEffectTick({living} who, int amp) {{}}
                Object platform() {{ return new net.minecraft.world.effect.MobEffect(); }}
            }}""",
        })
        jar = self.root / "synthetic.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in sorted((self.root / "demo").glob("*.class")):
                archive.write(path, "demo/" + path.name)
        row, = port_hooks.scan([dict(port=str(self.root), jar=str(jar))])
        found = {hook["owner"] + "." + hook["method"]: hook["targets"]
                 for hook in row["hooks"] if hook["kind"] == "override"}
        self.assertEqual(found, {
            "demo/Named.applyEffectTick" + TICK: [BASE + ".applyEffectTick" + TICK],
            "demo/Named.isDurationEffectTick" + TIMING: [BASE + ".isDurationEffectTick" + TIMING],
            "demo/Remapped.m_6742_" + TICK: [BASE + ".m_6742_" + TICK],
            "demo/Remapped.m_6584_" + TIMING: [BASE + ".m_6584_" + TIMING],
        })


if __name__ == "__main__":
    unittest.main()
