package dev.moddedmc.testkit.reference;

import com.mojang.logging.LogUtils;
import com.mojang.blaze3d.platform.NativeImage;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Screenshot;
import net.minecraft.client.gui.screens.TitleScreen;
import net.neoforged.api.distmarker.Dist;
import net.neoforged.fml.ModList;
import net.neoforged.fml.common.Mod;
import net.neoforged.neoforge.client.event.RenderFrameEvent;
import net.neoforged.neoforge.common.NeoForge;
import org.lwjgl.glfw.GLFW;

/** Only loaded into the isolated reference client, never into the oracle server. */
@Mod(value = "moddedmc_testkit", dist = Dist.CLIENT)
public final class ReferenceTestkit {
    private boolean smokeCaptured;
    private boolean focusObserved;
    private long titleSince;

    public ReferenceTestkit() {
        if (enabled()) {
            LogUtils.getLogger().info("Reference client testkit loaded (NeoForge 1.21.1)");
            if ("1".equals(System.getenv("MODDEDMC_TESTKIT_BOOTSTRAP_SMOKE"))) {
                NeoForge.EVENT_BUS.addListener(this::captureBootstrap);
            }
        }
    }

    public static boolean enabled() {
        String token = System.getenv("MODDEDMC_TESTKIT_TOKEN");
        return token != null && token.matches("[0-9a-fA-F]{64,}");
    }

    // Temporary bootstrap probe: prove the pinned client renders a real frame,
    // with Create and this dev mod loaded, before advertising wire capabilities.
    private void captureBootstrap(RenderFrameEvent.Post event) {
        Minecraft client = Minecraft.getInstance();
        if (smokeCaptured) {
            return;
        }
        focusObserved |= GLFW.glfwGetWindowAttrib(client.getWindow().getWindow(), GLFW.GLFW_FOCUSED) != 0;
        if (client.getOverlay() != null || !(client.screen instanceof TitleScreen)) {
            titleSince = 0;
            return;
        }
        long now = System.nanoTime();
        if (titleSince == 0) {
            titleSince = now;
            return;
        }
        if (now - titleSince < 2_500_000_000L) {
            return; // let the title logo and controls fade in
        }
        smokeCaptured = true;
        try {
            String version = ModList.get().getModContainerById("create")
                    .orElseThrow().getModInfo().getVersion().toString();
            if (!"6.0.10".equals(version)) {
                throw new IllegalStateException("Unexpected Create version: " + version);
            }
            if (focusObserved) {
                throw new IllegalStateException("Reference client unexpectedly acquired desktop focus");
            }
            Path screenshots = Path.of(System.getenv("MODDEDMC_TESTKIT_RUN_DIR"), "screenshots");
            Files.createDirectory(screenshots);
            try (NativeImage frame = Screenshot.takeScreenshot(client.getMainRenderTarget())) {
                if (frame.getWidth() != 1280 || frame.getHeight() != 720) {
                    throw new IllegalStateException("Unexpected framebuffer: " + frame.getWidth() + "x" + frame.getHeight());
                }
                frame.writeToFile(screenshots.resolve("bootstrap.png"));
                LogUtils.getLogger().info("REFERENCE BOOTSTRAP PASS: Create {}, {}x{}, focusObserved={}",
                        version, frame.getWidth(), frame.getHeight(), focusObserved);
            }
        } catch (IOException | RuntimeException failure) {
            LogUtils.getLogger().error("REFERENCE BOOTSTRAP FAIL", failure);
        } finally {
            client.stop();
        }
    }
}
