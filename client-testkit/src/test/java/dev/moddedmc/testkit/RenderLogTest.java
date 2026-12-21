package dev.moddedmc.testkit;

import org.apache.logging.log4j.Level;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class RenderLogTest {
    @Test void missingBlockAndItemModelsAreCapturedAtWarningLevel() {
        for (String message : new String[] {
            "Missing block model: minecraft:block/waxed_copper_trapdoor",
            "Missing item model: example:item/missing",
            "MISSING BLOCK MODEL: example:block/missing",
            "Missing model: example:block/old_warning",
            "Missing texture: example:block/texture"
        }) {
            assertTrue(RenderLog.isDiagnostic(Level.WARN, "Minecraft", "Worker-Main-2", message), message);
            assertFalse(RenderLog.isDiagnostic(Level.INFO, "Minecraft", "Worker-Main-2", message), message);
        }
    }

    @Test void asynchronousRigFailuresCountEvenWhenOtherDisplaysRender() {
        String vulkan = "com.mojang.renderpearl.backend.vulkan.VulkanDebug$Enabled";
        assertFalse(RenderLog.isDiagnostic(Level.ERROR, vulkan, "Render thread",
                "loader_get_json: Failed to open JSON file C:\\tools\\renderdoc.json"));
        assertTrue(RenderLog.isDiagnostic(Level.ERROR, vulkan, "Render thread", "Validation Error: bad image layout"));
        assertTrue(RenderLog.isDiagnostic(Level.ERROR, "GeckoLib", "Worker-Main-7",
            "Error loading resource: example:geckolib/animations/armor/coat.animation.json"));
        assertTrue(RenderLog.isDiagnostic(Level.WARN, "moddedmc", "Worker-Main-1",
            "Ignoring rig example:bird with missing geometry, clip, or texture"));
        assertFalse(RenderLog.isDiagnostic(Level.INFO, "GeckoLib", "Render thread",
            "Loaded 18 models and 15 animations from resources"));
    }

    @Test void unrelatedOfflineAuthenticationAndOrdinaryWarningsAreIgnored() {
        assertFalse(RenderLog.isDiagnostic(Level.ERROR, "com.mojang.authlib.yggdrasil.YggdrasilUserApiService",
            "Worker-Main-2", "Failed to fetch user properties"));
        assertFalse(RenderLog.isDiagnostic(Level.WARN, "Minecraft", "Render thread", "Missing profile key"));
        assertTrue(RenderLog.isDiagnostic(Level.ERROR, "net.minecraft.client.renderer.GameRenderer",
            "Worker-Main-2", "Unexpected rendering exception"));
    }
}
