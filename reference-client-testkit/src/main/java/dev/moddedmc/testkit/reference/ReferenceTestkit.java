package dev.moddedmc.testkit.reference;

import com.mojang.logging.LogUtils;
import com.mojang.blaze3d.platform.NativeImage;
import dev.moddedmc.testkit.Transport;
import dev.moddedmc.testkit.Wire;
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
import net.neoforged.neoforge.client.event.ClientTickEvent;
import net.neoforged.neoforge.client.event.ToastAddEvent;
import net.neoforged.neoforge.common.NeoForge;
import org.lwjgl.glfw.GLFW;

/** Only loaded into the isolated reference client, never into the oracle server. */
@Mod(value = "moddedmc_testkit", dist = Dist.CLIENT)
public final class ReferenceTestkit {
    private boolean smokeCaptured;
    private boolean focusObserved;
    private long titleSince;
    private Transport transport;
    private ReferenceClientCommands commands;

    public ReferenceTestkit() {
        if (enabled()) {
            LogUtils.getLogger().info("Reference client testkit loaded (NeoForge 1.21.1)");
            if ("1".equals(System.getenv("MODDEDMC_TESTKIT_BOOTSTRAP_SMOKE"))) {
                NeoForge.EVENT_BUS.addListener(this::captureBootstrap);
            } else {
                NeoForge.EVENT_BUS.addListener(this::suppressToast);
                NeoForge.EVENT_BUS.addListener(this::frame);
                NeoForge.EVENT_BUS.addListener(this::tick);
            }
        }
    }

    private static String verifyRelease() {
        var mods = ModList.get();
        String version = mods.getModContainerById(ReferenceProfile.ID)
                .orElseThrow().getModInfo().getVersion().toString();
        if (!ReferenceProfile.VERSION.equals(version)) {
            throw new IllegalStateException("Unexpected " + ReferenceProfile.NAME + " version: " + version);
        }
        if (ReferenceProfile.KINETICS == null && (mods.isLoaded("create") || mods.isLoaded("flywheel"))) {
            throw new IllegalStateException("Create or Flywheel present in a standalone reference run");
        }
        return version;
    }

    private void suppressToast(ToastAddEvent event) { event.setCanceled(true); }

    public static boolean enabled() {
        String token = System.getenv("MODDEDMC_TESTKIT_TOKEN");
        return token != null && token.matches("[0-9a-fA-F]{64,}");
    }

    private void frame(RenderFrameEvent.Post event) {
        Minecraft client = Minecraft.getInstance();
        if (GLFW.glfwGetWindowAttrib(client.getWindow().getWindow(), GLFW.GLFW_FOCUSED) != 0) {
            LogUtils.getLogger().error("Reference client acquired desktop focus; terminating owned run");
            client.stop();
            return;
        }
        if (commands != null) { commands.onFrame(); return; }
        if (client.getOverlay() != null || !(client.screen instanceof TitleScreen)) return;
        try {
            verifyRelease();
            Path dir = Path.of(System.getenv("MODDEDMC_TESTKIT_RUN_DIR")).toRealPath();
            if (!client.gameDirectory.toPath().toRealPath().equals(dir.resolve("game").toRealPath())) {
                throw new IOException("Reference game directory mismatch");
            }
            String username = System.getenv("MODDEDMC_TESTKIT_USERNAME");
            if (!client.getUser().getName().equals(username)) throw new IOException("Reference username mismatch");
            transport = new Transport(Integer.parseInt(System.getenv("MODDEDMC_TESTKIT_PORT")),
                    System.getenv("MODDEDMC_TESTKIT_TOKEN"), "1.21.1", "neoforge", ReferenceClientCommands.CAPABILITIES);
            commands = new ReferenceClientCommands(client, dir);
            transport.start(dir, username);
            LogUtils.getLogger().info("Reference client wire ready");
        } catch (IOException | RuntimeException failure) {
            LogUtils.getLogger().error("Reference client wire startup failed", failure);
            client.stop();
        }
    }

    private void tick(ClientTickEvent.Post event) {
        if (transport == null || commands == null) return;
        commands.onTick();
        if (transport.isClosed()) {
            try { transport.close(); } catch (IOException failure) {
                LogUtils.getLogger().warn("Reference transport close failed", failure);
            }
            Minecraft.getInstance().stop();
            return;
        }
        Wire.Request request = transport.poll();
        if (request == null) return;
        commands.submit(request.command(), request.args(), request.deadline()).whenComplete((reply, failure) -> {
            if (failure != null) request.reply().complete(Wire.error(request.id(), "FAIL", "INTERNAL", "Client dispatch failed"));
            else if ("PASS".equals(reply.status())) request.reply().complete(Wire.pass(request.id(), reply.result()));
            else request.reply().complete(Wire.error(request.id(), reply.status(), reply.code(), reply.message()));
        });
    }

    // Temporary bootstrap probe: prove the pinned client renders a real frame,
    // with the selected release and this dev mod loaded, before advertising wire capabilities.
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
            String version = verifyRelease();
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
                LogUtils.getLogger().info("REFERENCE BOOTSTRAP PASS: {} {}, {}x{}, focusObserved={}",
                        ReferenceProfile.NAME, version, frame.getWidth(), frame.getHeight(), focusObserved);
            }
        } catch (IOException | RuntimeException failure) {
            LogUtils.getLogger().error("REFERENCE BOOTSTRAP FAIL", failure);
        } finally {
            client.stop();
        }
    }
}
