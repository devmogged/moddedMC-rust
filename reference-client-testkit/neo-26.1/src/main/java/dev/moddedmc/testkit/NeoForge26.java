package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import com.mojang.logging.LogUtils;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayDeque;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ConcurrentSkipListSet;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.Supplier;
import javax.imageio.ImageIO;
import net.minecraft.client.CameraType;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Screenshot;
import net.minecraft.client.gui.screens.ConnectScreen;
import net.minecraft.client.gui.screens.DisconnectedScreen;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.client.gui.screens.inventory.InventoryScreen;
import net.minecraft.client.multiplayer.ServerData;
import net.minecraft.client.multiplayer.resolver.ServerAddress;
import net.minecraft.client.renderer.chunk.ChunkSectionLayer;
import net.minecraft.client.renderer.chunk.CompiledSectionMesh;
import net.minecraft.core.SectionPos;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.item.CreativeModeTabs;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.phys.Vec3;
import net.neoforged.api.distmarker.Dist;
import net.neoforged.fml.common.Mod;
import net.neoforged.neoforge.client.event.ClientTickEvent;
import net.neoforged.neoforge.client.event.RenderFrameEvent;
import net.neoforged.neoforge.client.event.ToastAddEvent;
import net.neoforged.neoforge.common.NeoForge;
import org.apache.logging.log4j.Level;
import org.apache.logging.log4j.LogManager;
import org.apache.logging.log4j.core.LogEvent;
import org.apache.logging.log4j.core.Logger;
import org.apache.logging.log4j.core.appender.AbstractAppender;
import org.lwjgl.glfw.GLFW;

import static dev.moddedmc.testkit.Wire.*;

/** Client-only 26.1.2 adapter. Commands run on the game thread and never drive desktop input. */
@Mod(value = "moddedmc_testkit", dist = Dist.CLIENT)
public final class NeoForge26 {
    public static final AtomicInteger COMPILING = new AtomicInteger();
    private static final List<String> COMMANDS = List.of("ping", "join", "reconnect", "disconnect",
            "camera", "wait_ticks", "wait_chunks", "use", "screenshot", "assert_no_render_errors",
            "assert_render_diagnostics", "assert_sound", "item_catalog", "open_screen", "close_screen", "shutdown");

    private record PlayedSound(String id, long tick) {}
    private final ArrayDeque<PlayedSound> sounds = new ArrayDeque<>();
    private long previousCommand, expiredThrough = -1;
    private final AtomicReference<String> renderError = new AtomicReference<>();
    private final ConcurrentSkipListSet<String> assetWarnings = new ConcurrentSkipListSet<>();
    private Minecraft mc;
    private Path run;
    private Transport transport;
    private Request request;
    private Supplier<JsonObject> pending;
    private int lastPort, stable;
    private long ticks, frames;
    private boolean held, hideGui;
    private JsonObject terrain;

    public NeoForge26() {
        if (!System.getenv().getOrDefault("MODDEDMC_TESTKIT_TOKEN", "").matches("[0-9a-fA-F]{64,}"))
            throw new IllegalStateException("Use the harness-owned reference client");
        recordErrors();
        NeoForge.EVENT_BUS.addListener((ToastAddEvent event) -> event.setCanceled(true));
        NeoForge.EVENT_BUS.addListener(this::frame);
        NeoForge.EVENT_BUS.addListener(this::tick);
    }

    private void recordErrors() {
        var appender = new AbstractAppender("reference-render-diagnostics", null, null, true, null) {
            @Override public void append(LogEvent event) {
                if (!event.getLevel().isMoreSpecificThan(Level.WARN)) return;
                String message = event.getMessage().getFormattedMessage();
                String lower = message.toLowerCase(Locale.ROOT);
                String source = event.getLoggerName();
                boolean asset = lower.contains("missing texture") || lower.contains("missing model")
                        || lower.contains("missing item model") || lower.contains("missing block model")
                        || lower.contains("missing sprite") || lower.contains("failed to bake")
                        || lower.contains("unable to load model") || lower.contains("failed to load model")
                        || lower.contains("failed to reload") || lower.contains("resource reload failed")
                        || lower.contains("failed to render") || lower.contains("error rendering")
                        || lower.contains("couldn't render");
                if (event.getLevel().isMoreSpecificThan(Level.ERROR) && (asset ||
                        source.contains(".renderer.") || source.contains(".texture.") ||
                        source.contains(".resources.model.") || event.getThreadName().equals("Render thread")))
                    renderError.compareAndSet(null, source + ": " + message);
                else if (asset) assetWarnings.add(message.trim().replaceAll("\\s+", " "));
            }
        };
        appender.start();
        ((Logger) LogManager.getRootLogger()).addAppender(appender);
    }

    private void frame(RenderFrameEvent.Post event) {
        mc = Minecraft.getInstance();
        frames++;
        if (GLFW.glfwGetWindowAttrib(mc.getWindow().handle(), GLFW.GLFW_FOCUSED) != 0) {
            LogUtils.getLogger().error("Reference window acquired desktop focus");
            mc.stop();
            return;
        }
        if (transport != null || mc.getOverlay() != null || !(mc.screen instanceof TitleScreen)) return;
        try {
            run = Path.of(System.getenv("MODDEDMC_TESTKIT_RUN_DIR")).toRealPath();
            String username = System.getenv("MODDEDMC_TESTKIT_USERNAME");
            if (!mc.gameDirectory.toPath().toRealPath().equals(run.resolve("game").toRealPath())
                    || !mc.getUser().getName().equals(username))
                throw new IOException("Unexpected reference directory or username");
            transport = new Transport(Integer.parseInt(System.getenv("MODDEDMC_TESTKIT_PORT")),
                    System.getenv("MODDEDMC_TESTKIT_TOKEN"), "26.1.2", "neoforge", COMMANDS);
            mc.getSoundManager().addListener((sound, definition, range) -> {
                if (sounds.size() == 4096) expiredThrough = sounds.removeFirst().tick();
                sounds.addLast(new PlayedSound(sound.getIdentifier().toString(), ticks));
            });
            transport.start(run, username);
        } catch (IOException | RuntimeException failure) {
            LogUtils.getLogger().error("Reference startup failed", failure);
            mc.stop();
        }
    }

    private void tick(ClientTickEvent.Post event) {
        ticks++;
        if (transport == null) return;
        if (transport.isClosed()) {
            try { transport.close(); } catch (IOException ignored) {}
            mc.stop();
            return;
        }
        try {
            if (request == null) {
                request = transport.poll();
                if (request == null) return;
                stable = 0;
                terrain = null;
                hideGui = mc.options.hideGui;
                pending = start(request.command(), request.args());
                previousCommand = ticks;
            }
            if (System.nanoTime() >= request.deadline()) {
                fail("TIMEOUT", request.command() + " stalled on " + mc.screen + ", terrain=" + terrain);
                return;
            }
            JsonObject result = pending.get();
            if (result != null) finish(pass(request.id(), result));
        } catch (IllegalArgumentException e) {
            fail("BAD_REQUEST", e.getMessage());
        } catch (RuntimeException e) {
            fail("ASSERTION", e.toString());
        }
    }

    private void fail(String code, String message) {
        release();
        finish(error(request.id(), "FAIL", code, message));
    }

    private void finish(JsonObject reply) {
        mc.options.hideGui = hideGui;
        request.reply().complete(reply);
        pending = null;
        request = null;
    }

    private boolean connected() {
        return mc.player != null && mc.level != null && mc.getConnection() != null
                && mc.getConnection().isAcceptingMessages();
    }

    private Supplier<JsonObject> start(String command, JsonObject args) {
        return switch (command) {
            case "ping" -> () -> object("connected", connected(), "client_tick", ticks);
            case "item_catalog" -> () -> catalog(string(args, "namespace"));
            case "assert_sound" -> {
                if (args.has("stopped") && args.get("stopped").getAsBoolean())
                    throw new IllegalArgumentException("The reference adapter only records playback");
                String id = string(args, "id");
                long since = args.has("since_tick") ? integer(args, "since_tick", 0, Integer.MAX_VALUE) : previousCommand;
                if (since > ticks) throw new IllegalArgumentException("Future observation tick");
                yield () -> {
                    if (since <= expiredThrough) throw new IllegalStateException("Sound history expired");
                    var observed = sounds.stream().filter(s -> s.id().equals(id) && s.tick() >= since)
                            .mapToLong(PlayedSound::tick).summaryStatistics();
                    return observed.getCount() == 0 ? null :
                            object("count", observed.getCount(), "tick", observed.getMax());
                };
            }
            case "open_screen" -> {
                if (!connected() || mc.screen != null || !"inventory".equals(string(args, "screen"))) {
                    throw new IllegalStateException("Expected an in-world inventory request");
                }
                mc.setScreen(new InventoryScreen(mc.player));
                yield () -> mc.screen instanceof InventoryScreen ? object("screen", "inventory") : null;
            }
            case "close_screen" -> {
                if (!(mc.screen instanceof InventoryScreen inventory)) throw new IllegalStateException("No inventory");
                inventory.onClose();
                yield () -> mc.screen == null ? object("closed", true) : null;
            }
            case "join", "reconnect" -> {
                if (connected()) throw new IllegalStateException("Already connected");
                if (command.equals("join")) {
                    if (!string(args, "host").equals("127.0.0.1")) throw new IllegalArgumentException("Loopback only");
                    lastPort = integer(args, "port", 1, 65535);
                }
                if (lastPort == 0) throw new IllegalStateException("A previous join is required");
                var server = new ServerData("Harness", "127.0.0.1:" + lastPort, ServerData.Type.LAN);
                ConnectScreen.startConnecting(new TitleScreen(), mc, new ServerAddress("127.0.0.1", lastPort), server, false, null);
                yield () -> {
                    if (mc.screen instanceof DisconnectedScreen) throw new IllegalStateException("Server disconnected the client");
                    return connected() && mc.screen == null ? object("username", mc.getUser().getName(),
                            "dimension", mc.level.dimension().identifier().toString()) : null;
                };
            }
            case "disconnect" -> {
                release();
                mc.disconnect(new TitleScreen(), false);
                yield () -> mc.player == null && mc.level == null ? object("connected", false) : null;
            }
            case "wait_ticks" -> {
                long start = ticks;
                int count = integer(args, "ticks", 0, 100000);
                yield () -> ticks - start >= count ? object("elapsed_ticks", ticks - start) : null;
            }
            case "camera" -> camera(args);
            case "wait_chunks" -> () -> ready() ? terrain : null;
            case "screenshot" -> capture(args);
            case "use" -> use(args);
            case "assert_no_render_errors", "assert_render_diagnostics" -> () -> {
                if (renderError.get() != null) throw new IllegalStateException(renderError.get());
                var expected = command.equals("assert_no_render_errors") ? List.of()
                        : args.getAsJsonArray("warnings").asList().stream().map(e -> e.getAsString()).sorted().toList();
                var observed = List.copyOf(assetWarnings);
                if (!observed.equals(expected)) throw new IllegalStateException("Asset warnings: " + observed);
                return object("errors", 0, "warnings", observed);
            };
            case "shutdown" -> () -> object("exiting", true);
            default -> throw new IllegalArgumentException("Unknown command");
        };
    }

    private JsonObject catalog(String namespace) {
        if (!connected()) throw new IllegalStateException("Join before inspecting item defaults");
        var items = new JsonObject();
        var tooltips = new JsonObject();
        var registry = BuiltInRegistries.ITEM;
        for (var id : registry.keySet().stream().filter(key -> key.getNamespace().equals(namespace)).sorted().toList()) {
            var stack = registry.getValue(id).getDefaultInstance();
            var repair = stack.get(DataComponents.REPAIRABLE);
            var tag = repair == null ? null : repair.items().unwrapKey().map(key -> key.location().toString()).orElse(null);
            var model = stack.get(DataComponents.ITEM_MODEL);
            var lines = Screen.getTooltipFromItem(mc, stack).stream().map(line -> line.getString()).toList();
            tooltips.add(id.toString(), GSON.toJsonTree(lines));
            var name = stack.getHoverName();
            var key = name.getContents() instanceof net.minecraft.network.chat.contents.TranslatableContents text
                    ? text.getKey() : null;
            items.add(id.toString(), object("name", name.getString(), "translation_key", key,
                    "model", model == null ? null : model.toString(),
                    "stack_size", stack.getMaxStackSize(), "durability", stack.getMaxDamage(), "repair_tag", tag));
        }
        var connection = mc.getConnection();
        CreativeModeTabs.tryRebuildTabContents(connection.enabledFeatures(), false, connection.registryAccess());
        var tabs = new LinkedHashMap<String, List<String>>();
        var creative = BuiltInRegistries.CREATIVE_MODE_TAB;
        for (var key : creative.keySet().stream().sorted().toList()) {
            var ids = creative.getValue(key).getDisplayItems().stream()
                    .map(stack -> registry.getKey(stack.getItem()))
                    .filter(id -> id.getNamespace().equals(namespace)).map(Object::toString).toList();
            if (!ids.isEmpty()) tabs.put(key.toString(), ids);
        }
        return object("count", items.size(), "items", items, "creative_tabs", tabs, "tooltips", tooltips);
    }

    private Supplier<JsonObject> camera(JsonObject args) {
        var pos = args.getAsJsonArray("pos");
        var feet = new Vec3(pos.get(0).getAsDouble(), pos.get(1).getAsDouble(), pos.get(2).getAsDouble());
        float yaw = args.get("yaw").getAsFloat(), pitch = args.get("pitch").getAsFloat();
        double tolerance = args.has("tolerance") ? args.get("tolerance").getAsDouble() : 0.01;
        if (Math.abs(pitch) > 90 || tolerance <= 0 || tolerance > 0.1)
            throw new IllegalArgumentException("Invalid camera");
        mc.options.setCameraType(CameraType.FIRST_PERSON);
        return () -> {
            if (!connected()) throw new IllegalStateException("No player");
            mc.player.setYRot(yaw % 360);
            mc.player.setXRot(pitch);
            var cam = mc.gameRenderer.getMainCamera();
            boolean matches = mc.player.isAlive() && mc.player.position().distanceTo(feet) <= tolerance
                    && cam.isInitialized() && cam.position().distanceTo(feet.add(0, mc.player.getEyeHeight(), 0)) <= tolerance
                    && Math.abs(Math.IEEEremainder(cam.yRot() - yaw, 360)) < .05 && Math.abs(cam.xRot() - pitch) < .05;
            stable = matches ? stable + 1 : 0;
            return stable >= 3 ? view() : null;
        };
    }

    private JsonObject view() {
        var cam = mc.gameRenderer.getMainCamera();
        var p = cam.position();
        return object("pos", List.of(p.x, p.y, p.z), "yaw", cam.yRot(), "pitch", cam.xRot());
    }

    private Supplier<JsonObject> use(JsonObject args) {
        if (!connected() || mc.screen != null) throw new IllegalStateException("Enter the world before using an item");
        String phase = args.has("phase") ? string(args, "phase") : "tap";
        if ("release".equals(phase)) {
            if (!held) throw new IllegalStateException("Use is not held");
            release();
            return () -> object("held", false);
        }
        if (held || !List.of("hold", "tap").contains(phase)) throw new IllegalArgumentException("Invalid use phase");
        int count = args.has("ticks") ? integer(args, "ticks", 1, 100000) : 1;
        long start = ticks;
        held = true;
        mc.options.keyUse.setDown(true);
        KeyMapping.click(mc.options.keyUse.getKey());
        return () -> {
            if (ticks - start < count) return null;
            if (phase.equals("tap")) release();
            return object("ticks", ticks - start, "held", held, "using_item", mc.player.isUsingItem());
        };
    }

    private void release() {
        if (!held) return;
        held = false;
        mc.options.keyUse.setDown(false);
        while (mc.options.keyUse.consumeClick()) { /* drop unconsumed test input */ }
    }

    private boolean ready() {
        if (!connected()) throw new IllegalStateException("No world");
        var camera = mc.gameRenderer.getMainCamera();
        var renderer = mc.levelRenderer;
        if (!camera.isInitialized() || renderer.getSectionRenderDispatcher() == null) {
            stable = 0;
            return false;
        }
        var center = ChunkPos.containing(camera.blockPosition());
        var light = mc.level.getChunkSource().getLightEngine();
        int missing = 0, unlit = 0, pending = 0;
        for (int z = center.z() - 1; z <= center.z() + 1; z++)
            for (int x = center.x() - 1; x <= center.x() + 1; x++) {
                if (!mc.level.hasChunk(x, z)) missing++;
                else if (!light.lightOnInColumn(SectionPos.getZeroNode(x, z))) unlit++;
            }
        var visible = renderer.getVisibleSections();
        for (var section : visible) {
            var mesh = section.getSectionMesh();
            if (mesh == CompiledSectionMesh.UNCOMPILED) pending++;
            if (mesh instanceof CompiledSectionMesh compiled) {
                for (var layer : ChunkSectionLayer.values()) {
                    if (!compiled.isEmpty(layer) && (!compiled.isVertexBufferUploaded(layer)
                            || !compiled.isIndexBufferUploaded(layer))) {
                        pending++;
                        break;
                    }
                }
            }
        }
        boolean complete = renderer.hasRenderedAllSections();
        int active = COMPILING.get();
        boolean ready = complete && missing == 0 && unlit == 0 && !light.hasLightWork() && !visible.isEmpty()
                && pending == 0 && active == 0 && mc.getOverlay() == null
                && (mc.screen == null || mc.screen instanceof InventoryScreen);
        terrain = object("ready", ready, "terrain_complete", complete, "active_compiles", active,
                "visible_sections", visible.size(), "pending_sections", pending, "missing_nearby_chunks", missing,
                "unlit_nearby_chunks", unlit, "light_work", light.hasLightWork(), "overlay", mc.getOverlay() != null);
        stable = ready ? stable + 1 : 0;
        return stable >= 3;
    }

    private Supplier<JsonObject> capture(JsonObject args) {
        String name = string(args, "name");
        if (!name.matches("[a-zA-Z0-9_-]{1,96}")) throw new IllegalArgumentException("Invalid capture name");
        mc.options.hideGui = args.has("hide_hud") && args.get("hide_hud").getAsBoolean();
        long start = frames;
        var result = new AtomicReference<JsonObject>();
        return new Supplier<>() {
            private boolean requested;

            @Override public JsonObject get() {
                if (!requested && ready() && frames >= start + 3) {
                    requested = true;
                    var camera = view();
                    var observed = terrain;
                    Screenshot.takeScreenshot(mc.getMainRenderTarget(), image -> {
                        try (image) {
                            Path folder = Files.createDirectories(run.resolve("screenshots"));
                            Path file = folder.resolve(name + ".png");
                            if (!folder.toRealPath().equals(folder) || Files.exists(file, java.nio.file.LinkOption.NOFOLLOW_LINKS))
                                throw new IOException("Unsafe or duplicate capture path");
                            image.writeToFile(file);
                            var png = ImageIO.read(file.toFile());
                            if (png == null || png.getWidth() != 1280 || png.getHeight() != 720)
                                throw new IOException("Expected a 1280x720 framebuffer");
                            var sample = CaptureQuality.sample(png);
                            if (sample.blank()) throw new IOException("Blank framebuffer");
                            result.set(object("path", "screenshots/" + name + ".png", "width", 1280,
                                    "height", 720, "camera", camera, "terrain", observed,
                                    "pixel_deviation", sample.deviation(), "bright_fraction", sample.brightFraction()));
                        } catch (IOException | RuntimeException failure) {
                            result.set(object("error", failure.toString()));
                        }
                    });
                }
                var reply = result.get();
                if (reply != null && reply.has("error")) throw new IllegalStateException(string(reply, "error"));
                return reply;
            }
        };
    }
}
