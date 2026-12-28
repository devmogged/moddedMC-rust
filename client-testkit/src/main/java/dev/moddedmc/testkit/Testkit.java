package dev.moddedmc.testkit;

import com.google.gson.*;
import com.mojang.blaze3d.platform.InputConstants;
import net.fabricmc.fabric.api.client.gametest.v1.FabricClientGameTest;
import net.fabricmc.fabric.api.client.gametest.v1.context.ClientGameTestContext;
import net.fabricmc.fabric.api.client.gametest.v1.screenshot.TestScreenshotOptions;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.*;
import net.minecraft.client.gui.components.inventory.SlotGroup;
import net.minecraft.client.gui.components.inventory.SlotWidget;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.components.events.ContainerEventHandler;
import net.minecraft.client.gui.components.debug.DebugScreenEntries;
import net.minecraft.client.gui.components.debug.DebugScreenProfile;
import net.minecraft.client.gui.components.debug.DebugScreenEntryStatus;
import net.minecraft.client.gui.screens.*;
import net.minecraft.client.gui.screens.advancements.AdvancementsScreen;
import net.minecraft.client.gui.screens.inventory.*;
import net.minecraft.client.input.CharacterEvent;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.input.MouseButtonInfo;
import net.minecraft.client.multiplayer.*;
import net.minecraft.client.multiplayer.resolver.ServerAddress;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.client.renderer.block.dispatch.BlockStateModelPart;
import net.minecraft.util.RandomSource;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.core.Registry;
import net.minecraft.tags.TagKey;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.ContainerInput;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.EnchantmentMenu;
import net.minecraft.world.inventory.Slot;
import dev.moddedmc.testkit.mixin.AdvancementsScreenAccess;
import dev.moddedmc.testkit.mixin.ContainerScreenAccess;
import dev.moddedmc.testkit.mixin.GameModeAccess;
import dev.moddedmc.companion.ManagedRecipeProbe;
import dev.moddedmc.testkit.mixin.ChatComponentAccess;
import dev.moddedmc.testkit.mixin.HudOverlayAccess;
import dev.moddedmc.testkit.mixin.WidgetTooltipAccess;
import dev.moddedmc.testkit.mixin.TooltipTextAccess;
import dev.moddedmc.testkit.mixin.MouseInputAccess;
import dev.moddedmc.testkit.mixin.MousePositionAccess;
import net.minecraft.world.phys.Vec3;
import java.io.IOException;
import javax.imageio.ImageIO;
import java.nio.file.*;
import java.util.*;

/** One long-lived Fabric gametest; its own thread drives only Fabric's in-client input. */
public final class Testkit implements FabricClientGameTest {
    private static final List<String> CAPABILITIES = List.of("hello", "ping", "join",
        "disconnect", "reconnect", "wait_ticks", "wait_position", "arm_player_teleport", "assert_player_teleport", "arm_landing", "landing_trace", "assert_landing", "look_at", "camera", "wait_chunks", "move",
        "jump", "sneak", "use", "attack", "hotbar_select", "key_press", "bind_key", "set_control_key", "open_screen",
        "close_screen", "read_screen", "screen_key", "screen_click", "screen_move", "type_text", "slot_click", "slot_drag", "scroll", "screenshot", "assert_screenshot_pixels", "assert_model", "assert_item_tint",
        "assert_display_cycle", "assert_block_part", "assert_map_waypoint",
        "assert_item_context", "assert_item_mesh", "assert_held_model_animation", "held_item_state", "wait_resource_pack", "reload_resources", "assert_sound", "set_subtitles", "assert_subtitle", "moving_audio", "assert_particle", "frame_stats",
        "assert_renderer", "entity_presentation", "assert_entity_effect", "entity_bounds", "assert_pick", "assert_render_state_changes", "assert_no_render_errors",
        "assert_break_stage", "assert_item_displays", "assert_item_display_interpolation", "assert_fluid_boxes", "assert_display_mesh", "assert_private_mesh", "assert_world_mesh", "assert_timed_block_model", "assert_placement_presentation", "assert_hud_text", "set_hud_hidden", "assert_block_tooltip", "assert_measurement",
        "assert_world_text", "assert_ponder_wires", "assert_ponder_parts", "assert_chat", "read_action_bar", "read_tag", "predict_interaction", "jvm_stats", "log_tail", "shutdown");
    private ClientGameTestContext ctx;
    private Path runDir;
    private long previousCommandTick;
    private long sincePreviousCommand;
    private int lastPort;
    private final Set<KeyMapping> heldKeys = new HashSet<>();

    @Override public void runTest(ClientGameTestContext context) {
        String token = System.getenv("MODDEDMC_TESTKIT_TOKEN");
        String dir = System.getenv("MODDEDMC_TESTKIT_RUN_DIR");
        if (token == null || dir == null) return;
        if (!token.matches("[0-9a-fA-F]{64,128}")) throw new IllegalArgumentException("Invalid run token");
        ctx = context;
        try {
            runDir = Path.of(dir).toRealPath();
            if (!FabricLoader.getInstance().getGameDir().toRealPath().equals(runDir.resolve("game").toRealPath()))
                throw new IllegalStateException("Unexpected game directory");
            int port = Integer.parseInt(System.getenv("MODDEDMC_TESTKIT_PORT"));
            boolean uncapped = "1".equals(System.getenv("MODDEDMC_TESTKIT_UNCAPPED"));
            ctx.runOnClient(mc -> {
                mc.options.pauseOnLostFocus = false;
                mc.options.renderDistance().set(6);
                mc.options.enableVsync().set(false);
                mc.options.framerateLimit().set(uncapped ? 260 : 60);
                mc.options.bobView().set(false);
                mc.options.fovEffectScale().set(0.0);
                mc.options.fov().set(70);
                mc.options.narrator().set(NarratorStatus.OFF);
                mc.options.narratorHotkey().set(false);
                mc.options.realmsNotifications().set(false);
                mc.options.telemetryOptInExtra().set(false);
                mc.options.inGameNotification().set(false);
                mc.options.musicToast().set(MusicToastDisplayState.NEVER);
                mc.getTutorial().setStep(net.minecraft.client.tutorial.TutorialSteps.NONE);
                mc.gui.toastManager().clear();
            });
            if (!Observations.safeWindow())
                throw new IllegalStateException("BLOCKED: native non-activating window could not be verified");
            try (Transport transport = new Transport(port, token, "26.4.1", "fabric", CAPABILITIES)) {
                transport.start(runDir, ctx.computeOnClient(mc -> mc.getUser().getName()));
                while (!transport.isClosed()) {
                    if (!Observations.safeWindow())
                        throw new IllegalStateException("BLOCKED: native test window acquired focus");
                    Wire.Request request = transport.poll();
                    if (request == null) { tick(); continue; }
                    try {
                        sincePreviousCommand = previousCommandTick;
                        previousCommandTick = Observations.clientTick();
                        check(request);
                        request.reply().complete(Wire.pass(request.id(), execute(request)));
                    } catch (Failure e) {
                        request.reply().complete(Wire.error(request.id(), e.status, e.code, e.getMessage()));
                    } catch (IllegalArgumentException | IllegalStateException | JsonParseException e) {
                        request.reply().complete(Wire.error(request.id(), "FAIL", "BAD_REQUEST", "Invalid argument or client state"));
                    } catch (Exception e) {
                        request.reply().complete(Wire.error(request.id(), "FAIL", "INTERNAL", e.getClass().getSimpleName()));
                    }
                }
            }
            disconnect();
            // Leaving drops the server pack and reloads. Exiting while workers still compile
            // Vulkan pipelines crashes inside the graphics driver.
            for (int i = 0; i < 5 || i < 600 && ctx.computeOnClient(mc -> mc.gui.overlay() != null); i++) tick();
        } catch (IOException e) { throw new IllegalStateException("Testkit transport failed", e); }
    }

    private static final class Failure extends RuntimeException {
        final String status, code;
        Failure(String status, String code, String message) {
            super(message); this.status = status; this.code = code;
        }
    }
    private static Failure blocked(String code, String message) { return new Failure("BLOCKED", code, message); }
    private static Failure fail(String code, String message) { return new Failure("FAIL", code, message); }
    private void checkActive(Wire.Request request) {
        if (request.reply().isCancelled()) throw fail("IO", "Controller disconnected");
        if (!Observations.safeWindow()) throw blocked("PREREQUISITE", "Native test window acquired focus");
    }
    private void check(Wire.Request request) {
        checkActive(request);
        if (System.nanoTime() >= request.deadline()) throw fail("TIMEOUT", "Deadline elapsed");
    }
    private void tick() { ctx.waitTick(); }
    private void waitTicks(Wire.Request r, int count) {
        for (int i = 0; i < count; i++) { check(r); tick(); }
    }
    private boolean connected() { return ctx.computeOnClient(mc -> mc.level != null && mc.player != null && mc.getConnection() != null); }
    private void requireConnected() { if (!connected()) throw blocked("NOT_CONNECTED", "No play connection"); }
    private JsonObject state() {
        return ctx.computeOnClient(mc -> Wire.object("connected", mc.level != null && mc.player != null,
            "client_tick", Observations.clientTick(), "username", mc.getUser().getName(),
            "native_window_unfocused", Observations.safeWindow(),
            "dimension", mc.level == null ? null : mc.level.dimension().identifier().toString()));
    }
    private void disconnect() {
        ctx.runOnClient(mc -> {
            ControlKey.clear();
            Observations.clearLanding();
            Observations.clearPlayerTeleport();
            MovingAudioObservation.clear();
            // Clearing the level alone leaves the play connection alive until keepalive timeout.
            if (mc.level != null) mc.level.disconnect(ClientLevel.DEFAULT_QUIT_MESSAGE);
            if (mc.level != null || mc.getConnection() != null) mc.disconnect(new TitleScreen(), false);
            else mc.gui.setScreen(new TitleScreen());
        });
        for (var key : heldKeys) ctx.getInput().releaseKey(key);
        heldKeys.clear();
        tick();
    }
    private JsonObject join(Wire.Request r, int port) {
        if (connected()) throw blocked("PREREQUISITE", "Disconnect before joining");
        ctx.runOnClient(mc -> {
            String address = "127.0.0.1:" + port;
            ServerData data = new ServerData("Test server", address, ServerData.Type.OTHER);
            data.setResourcePackStatus(ServerData.ServerPackStatus.ENABLED);
            ConnectScreen.startConnecting(new TitleScreen(), mc, ServerAddress.parseString(address), data, false, null);
        });
        try {
            while (!connected()) {
                check(r);
                if (ctx.computeOnClient(mc -> mc.gui.screen() instanceof DisconnectedScreen))
                    throw fail("IO", "Connection rejected");
                tick();
            }
        } catch (Failure e) { disconnect(); throw e; }
        lastPort = port;
        return state();
    }
    private static int integer(JsonObject a, String key, int min, int max, int defaultValue) {
        return a.has(key) ? Wire.integer(a, key, min, max) : defaultValue;
    }
    private static boolean bool(JsonObject a, String key, boolean defaultValue) {
        if (!a.has(key)) return defaultValue;
        var value = a.get(key);
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isBoolean())
            throw new IllegalArgumentException("Expected boolean: " + key);
        return value.getAsBoolean();
    }
    private JsonObject waitResourcePack(Wire.Request r) {
        requireConnected();
        JsonObject a = r.args();
        boolean required = bool(a, "required", true);
        boolean deadHttp = bool(a, "fixture_dead_http_offer", false);
        UUID id = a.has("id") ? UUID.fromString(Wire.string(a, "id")) : null;
        while (true) {
            checkActive(r);
            JsonObject result;
            try { result = ctx.computeOnClient(mc -> ResourcePacks.observe(mc, id, required, deadHttp, mc.gui.overlay() == null)); }
            catch (ReflectiveOperationException e) {
                throw blocked("UNSUPPORTED", "Pinned pack-manager observation unavailable");
            }
            if (result.get("satisfied").getAsBoolean()) {
                if (deadHttp && !result.get("fixture_dead_http_offer").getAsBoolean())
                    throw fail("ASSERTION", "Active pack did not advertise the deliberately refused HTTP fixture");
                result.remove("satisfied");
                return result;
            }
            if (System.nanoTime() >= r.deadline()) throw fail("ASSERTION", "Resource pack or loading overlay still pending");
            tick();
        }
    }
    private JsonObject assertEvent(Wire.Request r, String kind) {
        requireConnected();
        int expectedCount = kind.equals("particle") && r.args().has("count")
            ? Wire.integer(r.args(), "count", 0, Integer.MAX_VALUE) : -1;
        boolean subtitle = kind.equals("subtitle");
        String id = Wire.string(r.args(), subtitle ? "text" : "id");
        if (!subtitle) Identifier.parse(id);
        if (kind.equals("particle") && r.args().has("item_stack")) {
            if (!id.equals("minecraft:item")) throw new IllegalArgumentException("item_stack requires minecraft:item");
            var stack = r.args().getAsJsonObject("item_stack");
            kind = "item_particle";
            id = Observations.itemParticleKey(Wire.string(stack, "item"), Wire.string(stack, "model"),
                    Wire.integer(stack, "count", 1, 99), Wire.string(stack, "name"), Wire.string(stack, "sprite"));
        }
        long since = r.args().has("since_tick")
            ? Wire.integer(r.args(), "since_tick", 0, Integer.MAX_VALUE) : sincePreviousCommand;
        if (since > Observations.clientTick()) throw new IllegalArgumentException("Future observation tick");
        while (true) {
            checkActive(r);
            JsonObject result = Observations.eventStats(kind, id, since);
            if (result == null) throw blocked("PREREQUISITE", "Observation history expired");
            if (expectedCount >= 0) {
                long observedCount = result.get("count").getAsLong();
                if (observedCount != expectedCount) {
                    throw fail("ASSERTION", kind + " count for " + id + ": expected " + expectedCount + ", observed " + observedCount);
                }
                return result;
            }
            if (result.get("count").getAsLong() > 0) return result;
            if (System.nanoTime() >= r.deadline()) {
                String observed = kind.equals("item_particle")
                    ? "; observed item particles: " + Observations.observedIds(kind, since) : "";
                throw fail("ASSERTION", kind + " not observed: " + id + observed);
            }
            tick();
        }
    }
    private JsonObject movingAudio(Wire.Request r) {
        requireConnected();
        var args = r.args();
        String phase = Wire.string(args, "phase");
        if (phase.equals("arm")) {
            var id = Identifier.parse(Wire.string(args, "id"));
            var entity = UUID.fromString(Wire.string(args, "entity"));
            ctx.runOnClient(mc -> MovingAudioObservation.arm(mc, id, entity));
            return Wire.object("id", id.toString(), "entity", entity.toString());
        }
        boolean playing = phase.equals("playing");
        boolean expired = phase.equals("expired");
        if (!playing && !expired && !phase.equals("stopped")) throw new IllegalArgumentException("Unknown audio phase");
        int updates = Wire.integer(args, "updates", 0, Integer.MAX_VALUE);
        int lease = Wire.integer(args, "lease", 1, Integer.MAX_VALUE);
        int stops = phase.equals("stopped") ? 1 : 0;
        double gain = playing ? number(args.get("gain")) : 0;
        double pitch = playing ? number(args.get("pitch")) : 0;
        Vec3 pos = playing ? position(args) : null;
        MovingAudioObservation.Sample last = null;
        while (true) {
            checkActive(r);
            if (System.nanoTime() >= r.deadline())
                throw fail("ASSERTION", "Moving audio " + phase + ": " + (last == null ? "no mixer sample" : last.result()));
            var pending = ctx.computeOnClient(MovingAudioObservation::sample);
            if (pending == null) throw blocked("PREREQUISITE", "Arm moving audio in this connection first");
            while (!pending.isDone()) { check(r); tick(); }
            last = pending.join();
            var observed = last.client();
            var mixer = last.mixer();
            if (observed.badPacket() || observed.starts() > 1 || observed.wireStarts() > 1 || mixer.starts() > 1
                    || observed.updates() > updates || observed.stops() > stops)
                throw fail("ASSERTION", "Unexpected moving audio playback or payload: " + last.result());
            if (observed.starts() == 1 && observed.wireStarts() == 1 && mixer.starts() == 1 && observed.updates() == updates
                    && observed.stops() == stops && observed.lease() == lease && observed.tracked()
                    && expired == (observed.gameTime() >= observed.deadline())) {
                if (playing ? observed.firstStop() < 0 && observed.mapped() == 1 && observed.sameInstance() && observed.sameHandle()
                        && mixer.playing() && Math.abs(mixer.gain() - gain) < 0.001
                        && Math.abs(mixer.pitch() - pitch) < 0.001
                        && mixer.position().distanceTo(pos) < 0.08
                        && Math.abs(observed.volume() - gain) < 0.001
                        && Math.abs(observed.pitch() - pitch) < 0.001
                        && observed.position().distanceTo(pos) < 0.08
                        : observed.mapped() == 0 && mixer.source() == null && observed.firstStop() >= 0
                        && expired == (observed.firstStop() >= observed.deadline())
                        && observed.stoppedAfterWire() == !expired) return last.result();
            }
            tick();
        }
    }

    private JsonObject frameStats(Wire.Request r) {
        int frames = Wire.integer(r.args(), "frames", 1, 100000);
        Observations.startFrames(frames);
        try {
            JsonObject result;
            while ((result = Observations.frameStats()) == null) { check(r); tick(); }
            return result;
        } finally { Observations.stopFrames(); }
    }
    private static double number(JsonElement value) {
        if (value == null || !value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("Expected number");
        double n = value.getAsDouble();
        if (!Double.isFinite(n)) throw new IllegalArgumentException("Non-finite number");
        return n;
    }
    private static Vec3 position(JsonObject a) {
        JsonArray pos = a.getAsJsonArray("pos");
        if (pos.size() != 3) throw new IllegalArgumentException("Expected 3 coordinates");
        return new Vec3(number(pos.get(0)), number(pos.get(1)), number(pos.get(2)));
    }
    private JsonObject camera() {
        return ctx.computeOnClient(Testkit::cameraObservation);
    }
    private static JsonObject cameraObservation(Minecraft mc) {
        if (mc.player == null) return new JsonObject();
        var camera = mc.gameRenderer.mainCamera();
        Vec3 pos = camera.position();
        Entity view = mc.getCameraEntity();
        return Wire.object("pos", List.of(pos.x, pos.y, pos.z),
            "yaw", camera.yRot(), "pitch", camera.xRot(), "target", SpatialProbes.target(mc),
            "camera_entity", view == null ? null : view.getUUID().toString(),
            "camera_is_player", view == mc.player);
    }
    private JsonObject playerPosition() {
        return ctx.computeOnClient(mc -> {
            if (mc.player == null) throw blocked("NOT_CONNECTED", "No local player");
            Vec3 pos = mc.player.position();
            return Wire.object("pos", List.of(pos.x, pos.y, pos.z));
        });
    }
    private void look(JsonObject a) {
        requireConnected();
        if (a.has("pos")) {
            Vec3 target = position(a);
            float[] angles = ctx.computeOnClient(mc -> {
                Vec3 d = target.subtract(mc.player.getEyePosition());
                return new float[]{(float)(Math.toDegrees(Math.atan2(d.z, d.x)) - 90),
                    (float)-Math.toDegrees(Math.atan2(d.y, Math.hypot(d.x, d.z)))};
            });
            ctx.getInput().lookAt(angles[0], angles[1]);
        } else {
            double yaw = number(a.get("yaw")), pitch = number(a.get("pitch"));
            if (pitch < -90 || pitch > 90) throw new IllegalArgumentException("Invalid pitch");
            ctx.getInput().lookAt((float)(yaw % 360), (float)pitch);
        }
    }
    private static KeyMapping mapping(Minecraft client, String name) {
        return Arrays.stream(client.options.keyMappings).filter(key -> key.getName().equals(name))
                .findFirst().orElseThrow(() -> new IllegalArgumentException("Unknown mapping " + name));
    }

    private void hold(Wire.Request r, KeyMapping key, int duration) {
        ctx.getInput().holdKey(key);
        try { waitTicks(r, duration); }
        finally { ctx.getInput().releaseKey(key); }
    }

    private void holdWhileSneaking(Wire.Request r, KeyMapping key, int duration) {
        KeyMapping sneak = ctx.computeOnClient(mc -> mc.options.keyShift);
        if (heldKeys.contains(sneak) || ctx.computeOnClient(mc -> sneak.saveString().equals(key.saveString()))) {
            throw new IllegalArgumentException("Sneak mapping already held or shared with the action");
        }
        ctx.getInput().holdKey(sneak);
        try {
            waitTicks(r, 2);
            if (!ctx.computeOnClient(mc -> mc.player != null && mc.player.isShiftKeyDown())) {
                throw fail("ASSERTION", "Player did not start sneaking");
            }
            check(r);
            hold(r, key, duration);
        } finally {
            ctx.getInput().releaseKey(sneak);
        }
    }
    private JsonObject fixedCamera(Wire.Request r) {
        requireConnected();
        Vec3 feet = position(r.args());
        double yaw = number(r.args().get("yaw")), pitch = number(r.args().get("pitch"));
        if (pitch < -90 || pitch > 90) throw new IllegalArgumentException("Invalid pitch");
        double tolerance = r.args().has("tolerance") ? number(r.args().get("tolerance")) : 0.01;
        if (tolerance <= 0 || tolerance > 0.1) throw new IllegalArgumentException("Invalid camera tolerance");
        // The harness must teleport through the server console; never fake a player move.
        ctx.runOnClient(mc -> mc.options.setCameraType(CameraType.FIRST_PERSON));
        while (!ctx.computeOnClient(mc -> mc.player != null && mc.player.position().distanceTo(feet) <= tolerance)) {
            check(r); tick();
        }
        ctx.getInput().lookAt((float)(yaw % 360), (float)pitch);
        int stable = 0;
        while (stable < 3) {
            checkActive(r);
            if (System.nanoTime() >= r.deadline())
                throw fail("TIMEOUT", "Camera did not settle: feet=" + playerPosition() + ", camera=" + camera());
            tick();
            boolean matches = ctx.computeOnClient(mc -> {
                if (mc.player == null || !mc.player.isAlive()) return false;
                var cam = mc.gameRenderer.mainCamera();
                return mc.player.position().distanceTo(feet) <= tolerance &&
                    cam.position().distanceTo(feet.add(0, mc.player.getEyeHeight(), 0)) <= tolerance &&
                    Math.abs(Math.IEEEremainder(cam.yRot() - yaw, 360)) < 0.05 &&
                    Math.abs(cam.xRot() - pitch) < 0.05;
            });
            stable = matches ? stable + 1 : 0;
        }
        return camera();
    }
    private JsonObject waitChunks(Wire.Request r) {
        requireConnected();
        JsonObject observed = new JsonObject();
        int stable = 0;
        while (stable < 3) {
            checkActive(r);
            if (System.nanoTime() >= r.deadline())
                throw fail("TIMEOUT", "Terrain did not become ready: " + observed + ", camera=" + camera());
            observed = ctx.computeOnClient(CaptureState::terrain);
            stable = observed.get("ready").getAsBoolean() ? stable + 1 : 0;
            if (stable < 3) tick();
        }
        return observed;
    }
    private static JsonObject stack(ItemStack s) {
        return Wire.object("item", BuiltInRegistries.ITEM.getKey(s.getItem()).toString(), "count", s.getCount());
    }
    private static JsonObject itemProperties(ItemStack stack) {
        var model = stack.get(net.minecraft.core.component.DataComponents.ITEM_MODEL);
        var repair = stack.get(net.minecraft.core.component.DataComponents.REPAIRABLE);
        var tag = repair == null ? null : repair.items().unwrapKey().map(key -> key.location().toString()).orElse(null);
        var name = stack.getHoverName();
        var key = name.getContents() instanceof net.minecraft.network.chat.contents.TranslatableContents text
                ? text.getKey() : null;
        return Wire.object("model", model == null ? null : model.toString(),
            "name", name.getString(), "translation_key", key, "stack_size", stack.getMaxStackSize(),
            "durability", stack.getMaxDamage(), "repair_tag", tag);
    }
    private static void namedWidgets(ContainerEventHandler parent, String label, List<AbstractWidget> matches) {
        for (var child : parent.children()) {
            if (child instanceof AbstractWidget widget) {
                if (!widget.isVisible()) continue;
                if (widget.getMessage().getString().equals(label)) matches.add(widget);
            }
            if (child instanceof ContainerEventHandler nested) namedWidgets(nested, label, matches);
        }
    }
    private static List<AbstractWidget> namedWidgets(Screen screen, String label) {
        if (label.isBlank() || label.length() > 256) throw new IllegalArgumentException("Invalid widget label");
        List<AbstractWidget> matches = new ArrayList<>();
        if (screen != null) namedWidgets(screen, label, matches);
        return matches;
    }
    private static boolean reachesWidget(ContainerEventHandler parent, AbstractWidget widget, int x, int y) {
        var child = parent.getChildAt(x, y).orElse(null);
        return child == widget || child instanceof ContainerEventHandler nested && reachesWidget(nested, widget, x, y);
    }
    private static boolean clickableWidget(Screen screen, AbstractWidget widget) {
        int x = widget.getX() + widget.getWidth() / 2, y = widget.getY() + widget.getHeight() / 2;
        return widget.active && x >= 0 && y >= 0 && x < screen.width && y < screen.height
            && reachesWidget(screen, widget, x, y);
    }
    private static <T> JsonObject readTag(Registry<T> registry, Identifier tag, JsonObject args) {
        var named = registry.get(TagKey.create(registry.key(), tag))
            .orElseThrow(() -> fail("ASSERTION", "Client did not receive tag " + tag));
        var members = named.stream().map(holder -> registry.getKey(holder.value()).toString())
            .sorted().toList();
        var result = Wire.object("tag", tag.toString(), "members", members);
        if (args.has("entry")) {
            String entry = Identifier.parse(Wire.string(args, "entry")).toString();
            result.addProperty("contains", members.contains(entry));
        }
        return result;
    }

    private JsonObject readScreen(JsonObject a) {
        return ctx.computeOnClient(mc -> {
            Screen screen = mc.gui.screen();
            JsonObject info = Wire.object("class", screen == null ? null : screen.getClass().getName(),
                "title", screen == null ? null : screen.getTitle().getString(),
                "container_id", null, "slots", null, "cursor", null);
            if (a.has("expected_class") && !a.get("expected_class").equals(info.get("class"))) {
                throw fail("ASSERTION", "Expected screen " + a.get("expected_class") + ", got " + info.get("class"));
            }
            if (bool(a, "include_focused_edit", false)) {
                info.addProperty("focused_edit",
                    screen != null && screen.getFocused() instanceof net.minecraft.client.gui.components.EditBox box
                            && box.isFocused() ? box.getValue() : null);
            }
            if (bool(a, "include_jei_filter", false)) {
                if (!FabricLoader.getInstance().isModLoaded("jei")) throw blocked("PREREQUISITE", "JEI is not loaded");
                info.addProperty("jei_filter", JeiScreen.filter());
            }
            if (a.has("jei_recipe")) {
                if (!FabricLoader.getInstance().isModLoaded("jei")) throw blocked("PREREQUISITE", "JEI is not loaded");
                info.add("jei", JeiScreen.read(screen, Wire.string(a, "jei_recipe")));
            }
            if (a.has("creative_tab")) {
                if (!(screen instanceof CreativeModeInventoryScreen)) {
                    throw blocked("PREREQUISITE", "Open the Creative inventory first");
                }
                var id = Identifier.parse(Wire.string(a, "creative_tab"));
                var tab = BuiltInRegistries.CREATIVE_MODE_TAB.getOptional(id)
                        .orElseThrow(() -> fail("ASSERTION", "Unknown Creative tab " + id));
                var models = new JsonArray();
                for (var stack : tab.getDisplayItems()) {
                    var model = stack.get(net.minecraft.core.component.DataComponents.ITEM_MODEL);
                    models.add(model == null ? null : model.toString());
                }
                info.add("creative_tab", Wire.object("count", models.size(), "models", models));
            }
            if (a.has("button_above")) {
                if (!a.get("button_above").isJsonObject()) {
                    throw new IllegalArgumentException("button_above must be an object");
                }
                var labels = a.getAsJsonObject("button_above");
                String upperLabel = Wire.string(labels, "upper");
                String lowerLabel = Wire.string(labels, "lower");
                if (upperLabel.equals(lowerLabel)) throw new IllegalArgumentException("button_above needs distinct labels");
                var upperWidgets = namedWidgets(screen, upperLabel);
                var lowerWidgets = namedWidgets(screen, lowerLabel);
                if (upperWidgets.size() != 1 || lowerWidgets.size() != 1) {
                    throw fail("ASSERTION", "Expected one visible widget for each label: "
                            + upperLabel + " (" + upperWidgets.size() + "), "
                            + lowerLabel + " (" + lowerWidgets.size() + ")");
                }
                var upper = upperWidgets.getFirst();
                var lower = lowerWidgets.getFirst();
                info.addProperty("button_above", upper.getHeight() > 0 && lower.getHeight() > 0
                        && (long) upper.getY() + upper.getHeight() <= lower.getY());
            }
            if (a.has("button_label")) {
                String label = Wire.string(a, "button_label");
                var matches = namedWidgets(screen, label);
                if (matches.size() > 1) throw fail("ASSERTION", "Ambiguous widget label " + label);
                if (matches.isEmpty()) {
                    info.add("button", JsonNull.INSTANCE);
                } else {
                    var widget = matches.getFirst();
                    var tooltip = ((WidgetTooltipAccess) widget).testkitTooltip().get();
                    info.add("button", Wire.object("label", widget.getMessage().getString(),
                        "active", widget.active, "clickable", clickableWidget(screen, widget),
                        "text_fits", mc.font.width(widget.getMessage()) <= widget.getWidth() - 4,
                        "tooltip", tooltip == null ? null : net.minecraft.network.chat.CommonComponents.joinLines(((TooltipTextAccess) tooltip).testkitMessages()).getString()));
                }
            }
            if (a.has("include_registry_identity") || a.has("expected_menu_identity")) {
                String identity = null;
                if (screen != null) {
                    try {
                        identity = screen.getClass().getMethod("registryIdentity").invoke(screen).toString();
                    } catch (ReflectiveOperationException ignored) {
                        // Stock screens do not carry a companion layout ID.
                    }
                }
                info.add("menu_identity", Wire.GSON.toJsonTree(identity));
                if (a.has("expected_menu_identity") && !a.get("expected_menu_identity").equals(info.get("menu_identity"))) {
                    throw fail("ASSERTION", "Expected menu identity " + a.get("expected_menu_identity")
                            + ", got " + info.get("menu_identity"));
                }
            }
            if (a.has("include_experience") && a.get("include_experience").getAsBoolean()) {
                if (mc.player == null) throw blocked("PREREQUISITE", "No local player");
                info.add("experience", Wire.object("level", mc.player.experienceLevel,
                    "progress", mc.player.experienceProgress));
            }
            if (screen instanceof AdvancementsScreen advancementsScreen) {
                var tab = ((AdvancementsScreenAccess) advancementsScreen).testkitSelectedTab();
                String selected = tab == null ? null : tab.getRootAdvancement().id().toString();
                info.addProperty("advancement_tab", selected);
                if (a.has("tab") && !Wire.string(a, "tab").equals(selected))
                    throw fail("ASSERTION", "Expected advancement tab " + a.get("tab") + ", got " + selected);
            }
            if (screen instanceof AdvancementsScreen && a.has("advancement")) {
                var advancements = mc.getConnection().getAdvancements();
                var entry = advancements.get(Identifier.parse(Wire.string(a, "advancement")));
                var progress = entry == null ? null : advancements.progress().get(entry);
                info.addProperty("advancement_done", progress != null && progress.isDone());
                if (entry != null) entry.value().display().ifPresent(display -> {
                    info.addProperty("advancement_title", display.title().getString());
                    info.addProperty("advancement_description", display.description().getString());
                });
            }
            if (screen instanceof AbstractContainerScreen<?> container) {
                var menu = container.getMenu();
                JsonArray slots = new JsonArray();
                int tooltipSlot = integer(a, "tooltip_slot", 0, Math.max(0, menu.slots.size() - 1), -1);
                int barSlot = integer(a, "bar_slot", 0, Math.max(0, menu.slots.size() - 1), -1);
                int renderedModelSlot = integer(a, "rendered_model_slot", 0, Math.max(0, menu.slots.size() - 1), -1);
                boolean properties = a.has("include_item_properties") && a.get("include_item_properties").getAsBoolean();
                boolean layout = bool(a, "include_layout", false);
                if (layout && screen instanceof Observations.MenuText rendered) {
                    info.add("labels", Wire.GSON.toJsonTree(rendered.testkitLabels()));
                    info.addProperty("slot_hint", rendered.testkitSlotHint());
                }
                boolean tooltips = bool(a, "include_tooltips", false);
                for (var slot : menu.slots) {
                    ItemStack value = slot.getItem();
                    JsonObject item = stack(value);
                    if (properties && !value.isEmpty()) item.add("properties", itemProperties(value));
                    if (renderedModelSlot == slot.index && !value.isEmpty())
                        item.add("rendered_model", itemContextGeometry(mc, value, net.minecraft.world.item.ItemDisplayContext.GUI));
                    if (a.has("include_damage") && a.get("include_damage").getAsBoolean())
                        item.addProperty("damage", value.getDamageValue());
                    if (barSlot == slot.index) {
                        item.add("bar", Wire.object("visible", value.isBarVisible(),
                            "width", value.getBarWidth(), "color", value.getBarColor()));
                    }
                    item.addProperty("index", slot.index);
                    if (layout) {
                        item.addProperty("active", slot.isActive());
                        item.add("pos", Wire.GSON.toJsonTree(new int[] {slot.x, slot.y}));
                    }
                    item.add("tooltip", Wire.GSON.toJsonTree(tooltipSlot == slot.index || (tooltips && !value.isEmpty())
                        ? Screen.getTooltipFromItem(mc, slot.getItem()).stream().map(c -> c.getString()).toList() : null));
                    slots.add(item);
                }
                info.addProperty("container_id", menu.containerId);
                info.add("slots", slots);
                ItemStack carried = menu.getCarried();
                JsonObject cursor = stack(carried);
                if (properties && !carried.isEmpty()) cursor.add("properties", itemProperties(carried));
                info.add("cursor", cursor);
                if (menu instanceof EnchantmentMenu enchanting) {
                    var registry = mc.player.registryAccess().lookupOrThrow(Registries.ENCHANTMENT);
                    var offers = new JsonArray();
                    for (int i = 0; i < enchanting.costs.length; i++) {
                        var id = registry.get(enchanting.enchantClue[i])
                            .map(holder -> holder.key().identifier().toString()).orElse(null);
                        offers.add(Wire.object("cost", enchanting.costs[i], "id", id,
                            "level", enchanting.levelClue[i]));
                    }
                    info.add("enchantment_offers", offers);
                }
            }
            return info;
        });
    }
    private static AbstractContainerScreen<?> container(Minecraft mc) {
        if (!(mc.gui.screen() instanceof AbstractContainerScreen<?> screen))
            throw blocked("PREREQUISITE", "No open container screen");
        return screen;
    }
    private static Slot slot(AbstractContainerScreen<?> screen, int index) {
        if (index < 0 || index >= screen.getMenu().slots.size())
            throw new IllegalArgumentException("Slot index out of range");
        Slot slot = screen.getMenu().slots.get(index);
        if (!slot.isActive()) throw blocked("PREREQUISITE", "Slot is not active: " + Wire.object(
            "index", index, "container_id", screen.getMenu().containerId, "screen", screen.getClass().getSimpleName(),
            "slots", screen.getMenu().slots.size(), "stack", stack(slot.getItem())));
        return slot;
    }
    private static SlotWidget widget(net.minecraft.client.gui.screens.Screen screen, Slot slot) {
        for (var child : screen.children()) {
            if (!(child instanceof SlotGroup group)) continue;
            for (var widget : group.children()) if (widget.slot() == slot) return widget;
        }
        throw fail("ASSERTION", "Slot has no widget on this screen");
    }
    private static void positionPointer(Minecraft mc, double x, double y) {
        var window = mc.getWindow();
        var mouse = (MousePositionAccess) mc.mouseHandler;
        mouse.testkitXpos(x * window.getScreenWidth() / window.getGuiScaledWidth());
        mouse.testkitYpos(y * window.getScreenHeight() / window.getGuiScaledHeight());
    }

    private static boolean clickScreen(Minecraft mc, Screen screen, MouseButtonEvent press, MouseButtonEvent release) {
        // In 26.4 container slots hit-test the live pointer and input type, even on button events.
        // Scope both to this gesture in the isolated client. No SDL cursor or focus changes.
        var mouse = (MousePositionAccess) mc.mouseHandler;
        var input = (MouseInputAccess) mc;
        double oldX = mouse.testkitGetXpos(), oldY = mouse.testkitGetYpos();
        var oldType = mc.getLastInputType();
        try {
            input.testkitInputType(InputType.MOUSE);
            positionPointer(mc, press.x(), press.y());
            boolean accepted = screen.mouseClicked(press, false);
            try {
                if (release != press) {
                    positionPointer(mc, release.x(), release.y());
                    accepted = accepted && mc.gui.screen() == screen
                            && screen.mouseDragged(release, release.x() - press.x(), release.y() - press.y());
                }
            } finally { screen.mouseReleased(release); }
            return accepted;
        } finally {
            mouse.testkitXpos(oldX);
            mouse.testkitYpos(oldY);
            input.testkitInputType(oldType);
        }
    }

    private JsonObject slotClick(Wire.Request r) {
        var a = r.args();
        int index = Wire.integer(a, "slot", 0, Integer.MAX_VALUE);
        int button = Wire.integer(a, "button", 0, 1);
        ContainerInput mode = switch (a.has("mode") ? Wire.string(a, "mode") : "pickup") {
            case "pickup" -> ContainerInput.PICKUP;
            case "quick_move" -> ContainerInput.QUICK_MOVE;
            case "swap" -> ContainerInput.SWAP;
            case "throw" -> ContainerInput.THROW;
            default -> throw new IllegalArgumentException("Unsupported click mode");
        };
        check(r);
        ctx.runOnClient(mc -> {
            var screen = container(mc);
            Slot slot = slot(screen, index);
            ((ContainerScreenAccess)screen).testkitClick(widget(screen, slot), index, button, mode);
        });
        waitTicks(r, 1);
        return readScreen(a);
    }
    private JsonObject slotDrag(Wire.Request r) {
        var a = r.args();
        int button = Wire.integer(a, "button", 0, 1);
        JsonArray slots = a.getAsJsonArray("slots");
        if (slots == null || slots.isEmpty() || slots.size() > 1024)
            throw new IllegalArgumentException("Expected 1-1024 slot indices");
        Set<Integer> indices = new LinkedHashSet<>();
        for (JsonElement element : slots) {
            int index = Wire.integer(Wire.object("slot", element), "slot", 0, Integer.MAX_VALUE);
            if (!indices.add(index)) throw new IllegalArgumentException("Duplicate slot");
        }
        check(r);
        ctx.runOnClient(mc -> {
            var screen = container(mc);
            var access = (ContainerScreenAccess)screen;
            List<Slot> targets = indices.stream().map(i -> slot(screen, i)).toList();
            if (screen.getMenu().getCarried().isEmpty())
                throw blocked("PREREQUISITE", "Quick-craft requires a carried stack");
            int type = button == 0 ? AbstractContainerMenu.QUICKCRAFT_TYPE_CHARITABLE
                : AbstractContainerMenu.QUICKCRAFT_TYPE_GREEDY;
            access.testkitClick(null, -999, AbstractContainerMenu.getQuickcraftMask(
                AbstractContainerMenu.QUICKCRAFT_HEADER_START, type), ContainerInput.QUICK_CRAFT);
            for (Slot target : targets)
                access.testkitClick(widget(screen, target), target.index, AbstractContainerMenu.getQuickcraftMask(
                    AbstractContainerMenu.QUICKCRAFT_HEADER_CONTINUE, type), ContainerInput.QUICK_CRAFT);
            access.testkitClick(null, -999, AbstractContainerMenu.getQuickcraftMask(
                AbstractContainerMenu.QUICKCRAFT_HEADER_END, type), ContainerInput.QUICK_CRAFT);
        });
        waitTicks(r, 1);
        return readScreen(a);
    }
    private void targetSlot(int index) {
        double[] xy = ctx.computeOnClient(mc -> {
            var screen = container(mc);
            var access = (ContainerScreenAccess)screen;
            Slot target = slot(screen, index);
            var window = mc.getWindow();
            return new double[]{
                (access.testkitLeft() + target.x + 8.0) * window.getScreenWidth() / window.getGuiScaledWidth(),
                (access.testkitTop() + target.y + 8.0) * window.getScreenHeight() / window.getGuiScaledHeight()
            };
        });
        ctx.getInput().setCursorPos(xy[0], xy[1]);
    }
    private JsonObject screenshot(Wire.Request r) throws IOException {
        JsonObject a = r.args();
        String name = Wire.string(a, "name");
        if (!name.matches("[A-Za-z0-9_-]{1,80}")) throw new IllegalArgumentException("Invalid screenshot name");
        Path dir = runDir.resolve("screenshots");
        Files.createDirectories(dir);
        if (!dir.toRealPath().equals(dir) || Files.exists(dir.resolve(name + ".png"), LinkOption.NOFOLLOW_LINKS))
            throw new IllegalArgumentException("Unsafe or existing screenshot path");
        requireConnected();
        if (a.has("pos") || a.has("yaw")) { look(a); waitTicks(r, 2); }
        boolean hideHud = bool(a, "hide_hud", false);
        boolean hitboxes = bool(a, "show_hitboxes", false);
        DebugScreenProfile profile = hitboxes ? ctx.computeOnClient(mc -> Arrays.stream(DebugScreenProfile.values())
            .filter(mc.debugEntries::isUsingProfile).findFirst().orElse(null)) : null;
        DebugScreenEntryStatus previous = hitboxes ? ctx.computeOnClient(mc -> {
            if (mc.showOnlyReducedInfo())
                throw blocked("PREREQUISITE", "Reduced debug information restricts hitboxes");
            var old = mc.debugEntries.getStatus(DebugScreenEntries.ENTITY_HITBOXES);
            mc.debugEntries.setStatus(DebugScreenEntries.ENTITY_HITBOXES, DebugScreenEntryStatus.ALWAYS_ON);
            return old;
        }) : null;
        CaptureState.hideHud = hideHud;
        CaptureState.showHitboxes = hitboxes;
        try {
            waitTicks(r, 2);
            if (hitboxes && !ctx.computeOnClient(mc -> mc.debugEntries.isCurrentlyEnabled(DebugScreenEntries.ENTITY_HITBOXES)))
                throw blocked("PREREQUISITE", "Client debug hitboxes are not enabled");
            JsonObject terrain = bool(a, "wait_chunks", true) ? waitChunks(r) : Wire.object("skipped", true);
            check(r);
            if (!ctx.computeOnClient(mc -> mc.player != null && mc.player.isAlive()))
                throw fail("ASSERTION", "Cannot capture a gameplay screenshot of a dead player");
            Path path = ctx.takeScreenshot(TestScreenshotOptions.of(name).disableCounterPrefix()
                .withSize(1280, 720).withDestinationDir(dir));
            var png = ImageIO.read(path.toFile());
            if (png == null || png.getWidth() != 1280 || png.getHeight() != 720)
                throw fail("ASSERTION", "Invalid screenshot dimensions or PNG");
            var quality = CaptureQuality.sample(png);
            if (quality.blank())
                throw fail("ASSERTION", "Blank framebuffer: " + quality + " (retained " + name + ".png)");
            return Wire.object("path", runDir.relativize(path.toAbsolutePath()).toString().replace('\\','/'),
                "width", png.getWidth(), "height", png.getHeight(), "camera", camera(),
                "hide_hud", hideHud, "show_hitboxes", hitboxes, "terrain", terrain, "pixel_deviation", quality.deviation(),
                "bright_fraction", quality.brightFraction());
        } finally {
            CaptureState.hideHud = false;
            CaptureState.showHitboxes = false;
            if (hitboxes) ctx.runOnClient(mc -> {
                if (profile != null) mc.debugEntries.loadProfile(profile);
                else mc.debugEntries.setStatus(DebugScreenEntries.ENTITY_HITBOXES, previous);
            });
        }
    }
    private JsonObject assertScreenshotPixels(Wire.Request r) throws IOException {
        JsonObject a = r.args();
        var input = a.get("names");
        if (input == null || !input.isJsonArray() || input.getAsJsonArray().isEmpty()
                || input.getAsJsonArray().size() > 16) {
            throw new IllegalArgumentException("Expected 1 to 16 screenshot names");
        }
        int x = Wire.integer(a, "x", 0, 1279), y = Wire.integer(a, "y", 0, 719);
        int width = Wire.integer(a, "width", 1, 1280 - x);
        int height = Wire.integer(a, "height", 1, 720 - y);
        String color = Wire.string(a, "rgb");
        if (!color.matches("[0-9A-Fa-f]{6}")) throw new IllegalArgumentException("Expected six RGB hex digits");
        int rgb = Integer.parseInt(color, 16);
        int capacity = width * height * input.getAsJsonArray().size();
        int min = Wire.integer(a, "min", 0, capacity);
        int max = Wire.integer(a, "max", min, capacity);
        Path dir = runDir.resolve("screenshots");
        Map<String, Integer> counts = new LinkedHashMap<>();
        int total = 0;
        for (var value : input.getAsJsonArray()) {
            check(r);
            if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isString())
                throw new IllegalArgumentException("Expected screenshot name string");
            String name = value.getAsString();
            if (!name.matches("[A-Za-z0-9_-]{1,80}") || counts.containsKey(name))
                throw new IllegalArgumentException("Invalid or repeated screenshot name");
            Path path = dir.resolve(name + ".png");
            if (!Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS) || !path.toRealPath().equals(path))
                throw blocked("PREREQUISITE", "Missing or unsafe captured screenshot: " + name);
            var png = ImageIO.read(path.toFile());
            if (png == null || png.getWidth() != 1280 || png.getHeight() != 720)
                throw fail("ASSERTION", "Invalid screenshot dimensions or PNG: " + name);
            int count = ScreenshotPixels.count(png, x, y, width, height, rgb);
            counts.put(name, count);
            total += count;
        }
        if (total < min || total > max)
            throw fail("ASSERTION", "RGB " + color + " count " + total + " outside [" + min + "," + max + "]: " + counts);
        return Wire.object("rgb", color, "count", total, "frames", counts);
    }

    private static BlockPos blockPosition(JsonObject a) {
        Vec3 v = position(a);
        if (v.x != Math.floor(v.x) || v.y != Math.floor(v.y) || v.z != Math.floor(v.z))
            throw new IllegalArgumentException("Block coordinates must be integers");
        return BlockPos.containing(v);
    }

    // A static body can move to a display when another mod consumes its block carrier.
    // Keep rotating parts on the stricter display-only probes.
    private JsonObject blockPart(JsonObject a) {
        requireConnected();
        BlockPos pos = blockPosition(a);
        String expected = Identifier.parse(Wire.string(a, "expected")).toString();
        String display = Identifier.parse(Wire.string(a, "display")).toString();
        int min = integer(a, "min_sky_light", 0, 15, 0);
        int max = integer(a, "max_sky_light", min, 15, 15);
        var lights = ctx.computeOnClient(mc -> {
            if (!mc.level.hasChunkAt(pos)) throw blocked("PREREQUISITE", "Chunk not loaded");
            return RenderProbes.displayLights(mc, pos, 0, display);
        });
        if (lights.size() > 1) throw fail("ASSERTION", "Duplicate displays for " + display);
        JsonObject result;
        int sky;
        if (lights.isEmpty()) {
            // A particle sprite need not occur on any face of the model.
            if (!bool(a, "lighting", true) && !a.has("min_sky_light") && !a.has("max_sky_light"))
                return model(Wire.object("pos", a.get("pos"), "expected", expected), true);
            result = model(Wire.object("pos", a.get("pos"), "expected", expected, "lighting", true), true);
            sky = result.get("particle_min_sky_light").getAsInt();
        } else {
            sky = lights.getFirst();
            result = Wire.object("display", display);
        }
        if (sky < min || sky > max)
            throw fail("ASSERTION", "Expected surface skylight " + min + ".." + max + " for " + expected + ", observed " + sky);
        result.addProperty("surface_sky_light", sky);
        return result;
    }

    private JsonObject model(JsonObject a, boolean terrainOnly) {
        requireConnected();
        BlockPos pos = blockPosition(a);
        return ctx.computeOnClient(mc -> {
            if (!mc.level.hasChunkAt(pos)) throw blocked("PREREQUISITE", "Chunk not loaded");
            if (!terrainOnly && a.has("expected")) {
                String expected = net.minecraft.resources.Identifier.parse(Wire.string(a, "expected")).toString();
                boolean edges = bool(a, "display_edges", false);
                int radius = displayRadius(a);
                boolean prefix = bool(a, "display_prefix", false);
                var display = RenderProbes.displayModel(mc, pos, radius, expected, prefix, edges);
                if (display != null) {
                    if (edges && !display.has("display_edges")) throw blocked("UNSUPPORTED", "Fixed display geometry unavailable");
                    return display;
                }
                if (edges || prefix) throw fail("ASSERTION", "Expected item display " + expected);
            }
            var state = mc.level.getBlockState(pos);
            var set = mc.getModelManager().getBlockStateModelSet();
            var model = set.get(state);
            if (a.has("expected") && !bool(a, "expect_no_quads", false)
                    && FabricLoader.getInstance().isModLoaded("moddedmc-companion")) {
                try {
                    var logical = RenderProbes.logicalModel(mc, pos, state);
                    if (logical != null) model = logical;
                } catch (ReflectiveOperationException error) {
                    throw blocked("UNSUPPORTED", "Logical block model lookup unavailable: " + error);
                }
            }
            String block = BuiltInRegistries.BLOCK.getKey(state.getBlock()).toString();
            String particle = model.particleMaterial().sprite().contents().name().toString();
            if (state.isAir() || model == set.missingModel() || particle.equals("minecraft:missingno"))
                throw fail("ASSERTION", "Missing/empty block model at position: " + block);
            List<BlockStateModelPart> parts = new ArrayList<>();
            model.collectParts(RandomSource.create(state.getSeed(pos)), parts);
            Set<String> identities = new TreeSet<>(), sprites = new TreeSet<>();
            int quads = 0;
            List<Direction> faces = new ArrayList<>(Arrays.asList(Direction.values()));
            faces.add(null);
            for (var part : parts) {
                identities.addAll(Observations.modelIds(part));
                for (var face : faces) {
                    for (var quad : part.getQuads(face)) {
                        quads++;
                        sprites.add(quad.materialInfo().sprite().contents().name().toString());
                    }
                }
            }
            boolean empty = bool(a, "expect_no_quads", false);
            if (sprites.contains("minecraft:missingno") || (quads == 0) != empty)
                throw fail("ASSERTION", "Expected " + (empty ? "zero" : "nonempty")
                        + " baked geometry with valid textures at " + block + ", found " + quads + " quads " + sprites);
            if (a.has("expected")) {
                String expected = net.minecraft.resources.Identifier.parse(Wire.string(a, "expected")).toString();
                if (identities.isEmpty()) throw blocked("UNSUPPORTED", "Baked model identity unavailable for this model type");
                if (!identities.contains(expected))
                    throw fail("ASSERTION", "Expected baked model " + expected + "; observed " + identities);
            }
            var result = Wire.object("block", block, "models", identities, "particle_sprite", particle,
                "quad_sprites", sprites, "quads", quads, "missing", false);
            if (a.has("native_surface")) {
                try {
                    result.add("native_surface", NativeFluidProbe.surface(mc, pos, a.getAsJsonObject("native_surface")));
                } catch (ReflectiveOperationException error) {
                    throw blocked("UNSUPPORTED", "Native fluid tessellator unavailable: " + error);
                } catch (AssertionError error) {
                    throw fail("ASSERTION", error.getMessage());
                }
            }
            if (bool(a, "terrain_quads", false)) {
                // Observe emitted terrain quads, including companion suppression,
                // instead of merely inspecting the carrier's baked model.
                int[] emitted = {0};
                new net.minecraft.client.renderer.block.ModelBlockRenderer(true, true, mc.getBlockColors())
                    .tesselateBlock((x, y, z, quad, instance) -> emitted[0]++,
                        0, 0, 0, mc.level, pos, state, model, state.getSeed(pos));
                result.addProperty("terrain_visible", emitted[0] != 0);
                result.addProperty("terrain_quads", emitted[0]);
                result.addProperty("waterlogged", !state.getFluidState().isEmpty());
                result.addProperty("has_collision", !state.getCollisionShape(mc.level, pos).isEmpty());
            }
            if (bool(a, "lighting", false)) {
                // Probe the same tessellator as the terrain renderer, including
                // its sampled light coordinates rather than just block emission.
                int[] particleLight = {15, 0};
                new net.minecraft.client.renderer.block.ModelBlockRenderer(true, true, mc.getBlockColors())
                    .tesselateBlock((x, y, z, quad, instance) -> {
                        if (!quad.materialInfo().sprite().contents().name().toString().equals(particle)) return;
                        for (int vertex = 0; vertex < 4; vertex++) {
                            particleLight[0] = Math.min(particleLight[0], (instance.getLightCoords(vertex) >> 20) & 15);
                            particleLight[1]++;
                        }
                    }, 0, 0, 0, mc.level, pos, state, model, state.getSeed(pos));
                if (particleLight[1] == 0) throw blocked("UNSUPPORTED", "No tessellated faces using the model particle sprite");
                result.addProperty("particle_min_sky_light", particleLight[0]);
                result.addProperty("sky_light", mc.level.getBrightness(net.minecraft.world.level.LightLayer.SKY, pos));
                result.addProperty("block_light", mc.level.getBrightness(net.minecraft.world.level.LightLayer.BLOCK, pos));
                result.addProperty("solid_render", state.isSolidRender());
                result.addProperty("light_dampening", state.getLightDampening());
            }
            if (a.has("expected_rgb")) {
                int index = integer(a, "tint_index", 0, 255, 0);
                int expected = Wire.integer(a, "expected_rgb", 0, 0xffffff);
                var tint = mc.getBlockColors().getTintSource(state, index);
                if (tint == null) throw fail("ASSERTION", "No tint source for " + block + " index " + index);
                int color = tint.colorInWorld(state, mc.level, pos) & 0xffffff;
                if (color != expected) throw fail("ASSERTION", "Expected RGB " + expected + "; observed " + color);
                result.addProperty("tint_rgb", color);
            }
            return result;
        });
    }

    private JsonObject itemTint(JsonObject a) {
        requireConnected();
        int expected = Wire.integer(a, "expected_rgb", 0, 0xffffff);
        return ctx.computeOnClient(mc -> {
            var stack = mc.player.getMainHandItem();
            if (stack.isEmpty()) throw fail("ASSERTION", "No held item");
            var state = new net.minecraft.client.renderer.item.TrackingItemStackRenderState();
            mc.getItemModelResolver().updateForLiving(state, stack, net.minecraft.world.item.ItemDisplayContext.GUI, mc.player);
            if (!(state.getModelIdentity() instanceof List<?> elements))
                throw blocked("UNSUPPORTED", "Item model tint identity unavailable");
            var colors = elements.stream().filter(Integer.class::isInstance).map(Integer.class::cast)
                .map(color -> color & 0xffffff).toList();
            if (!colors.contains(expected)) throw fail("ASSERTION", "Expected item RGB " + expected + "; observed " + colors);
            return Wire.object("item_rgb", colors);
        });
    }

    private static int displayRadius(JsonObject args) {
        return args.has("display_radius") ? Wire.integer(args, "display_radius", 1, 8) : 0;
    }

    private JsonObject assertBreakStage(Wire.Request r) {
        requireConnected();
        var args = r.args();
        BlockPos pos = BlockPos.containing(position(args));
        int min = Wire.integer(args, "stage", -1, 9);
        int max = args.has("max_stage") ? Wire.integer(args, "max_stage", min, 9) : min;
        while (true) {
            checkActive(r);
            int stage = ctx.computeOnClient(mc -> {
                if (!mc.level.hasChunkAt(pos)) throw blocked("PREREQUISITE", "Chunk not loaded");
                var entries = mc.level.destructionProgress().get(pos.asLong());
                return entries == null || entries.isEmpty() ? -1 : entries.last().getProgress();
            });
            if (stage >= min && stage <= max) return Wire.object("stage", stage);
            if (System.nanoTime() >= r.deadline()) {
                throw fail("ASSERTION", "Expected break stage " + min + ".." + max + " at " + pos + ", observed " + stage);
            }
            tick();
        }
    }

    private JsonObject assertItemDisplays(JsonObject a) {
        requireConnected();
        BlockPos pos = BlockPos.containing(position(a));
        String model = Wire.string(a, "model");
        int expected = Wire.integer(a, "count", 0, 512);
        int radius = displayRadius(a);
        if (a.has("rig") && (!a.get("rig").isJsonPrimitive() || !a.getAsJsonPrimitive("rig").isBoolean()))
            throw new IllegalArgumentException("Expected rig boolean");
        boolean rig = a.has("rig") && a.get("rig").getAsBoolean();
        return ctx.computeOnClient(mc -> {
            if (!mc.level.hasChunkAt(pos)) throw blocked("PREREQUISITE", "Chunk not loaded");
            var lights = RenderProbes.displayLights(mc, pos, radius, model, rig);
            int count = lights.size();
            if (count != expected) throw fail("ASSERTION", "Expected " + expected +
                (rig ? " animated rig frames of " : " displays of ") + model + "; observed " + count);
            int minSky = a.has("min_sky_light") ? Wire.integer(a, "min_sky_light", 0, 15) : 0;
            if (lights.stream().anyMatch(light -> light < minSky))
                throw fail("ASSERTION", "Insufficient display skylight: " + lights);
            var result = Wire.object("model", model, "count", count, "sky_lights", lights);
            if (a.has("pose") && a.get("pose").getAsBoolean()) {
                try {
                    var poses = RenderProbes.displayPoses(mc, pos, radius, model);
                    if (poses.size() != expected) throw fail("ASSERTION", "Extracted pose count: " + poses.size());
                    result.add("poses", Wire.GSON.toJsonTree(poses));
                } catch (ReflectiveOperationException error) {
                    throw blocked("UNSUPPORTED", "Item display model context unavailable: " + error);
                }
            }
            if (a.has("glint_texture")) {
                try {
                    var textures = RenderProbes.displayGlints(mc, pos, radius, model);
                    String expectedTexture = Wire.string(a, "glint_texture");
                    if (!textures.equals(Set.of(expectedTexture)))
                        throw fail("ASSERTION", "Expected glint " + expectedTexture + "; observed " + textures);
                    result.add("glint_textures", Wire.GSON.toJsonTree(textures));
                } catch (ReflectiveOperationException error) {
                    throw blocked("UNSUPPORTED", "Item display glint material probe unavailable: " + error);
                }
            }
            if (a.has("sprites")) {
                if (!a.get("sprites").isJsonArray() || a.getAsJsonArray("sprites").size() > 64)
                    throw new IllegalArgumentException("Expected at most 64 display sprites");
                var expectedSprites = new TreeSet<String>();
                for (var sprite : a.getAsJsonArray("sprites")) {
                    if (!sprite.isJsonPrimitive() || !sprite.getAsJsonPrimitive().isString())
                        throw new IllegalArgumentException("Expected display sprite identifier");
                    expectedSprites.add(sprite.getAsString());
                }
                try {
                    var actual = RenderProbes.displaySprites(mc, pos, radius, model);
                    if (!actual.equals(expectedSprites))
                        throw fail("ASSERTION", "Expected display sprites " + expectedSprites + "; observed " + actual);
                    result.add("sprites", Wire.GSON.toJsonTree(actual));
                } catch (ReflectiveOperationException error) {
                    throw blocked("UNSUPPORTED", "Item display sprite probe unavailable: " + error);
                }
            }
            return result;
        });
    }

    private JsonObject assertWorldText(Wire.Request r) {
        requireConnected();
        String text = Wire.string(r.args(), "text");
        if (text.isEmpty() || text.length() > 256 || !r.args().has("visible")
                || !r.args().get("visible").isJsonPrimitive()
                || !r.args().getAsJsonPrimitive("visible").isBoolean())
            throw new IllegalArgumentException("Expected nonempty text and visible boolean");
        boolean expected = r.args().get("visible").getAsBoolean();
        ctx.runOnClient(mc -> WorldTextProbe.start(text));
        try {
            while (true) {
                checkActive(r);
                Boolean actual = ctx.computeOnClient(mc -> WorldTextProbe.sample());
                if (actual != null && actual == expected)
                    return Wire.object("text", text, "visible", actual);
                if (System.nanoTime() >= r.deadline())
                    throw fail("ASSERTION", "Expected world text visibility " + expected + ": " + text);
                tick();
            }
        } finally {
            ctx.runOnClient(mc -> WorldTextProbe.stop());
        }
    }

    private JsonObject assertDisplayCycle(Wire.Request r) {
        requireConnected();
        var args = r.args();
        BlockPos pos = BlockPos.containing(position(args));
        String model = Wire.string(args, "model");
        String alternate = Wire.string(args, "alternate");
        int period = Wire.integer(args, "period", 2, 100);
        int visible = Wire.integer(args, "visible_ticks", 1, period - 1);
        // Allow the first sample to fall anywhere in the cycle, including inside the pulse.
        var phases = new java.util.BitSet(period);
        phases.set(0, period);
        long first = -1;
        int on = 0;
        int off = 0;
        while (true) {
            checkActive(r);
            var sample = ctx.computeOnClient(mc -> {
                if (!mc.level.hasChunkAt(pos)) throw blocked("PREREQUISITE", "Chunk not loaded");
                int a = RenderProbes.displayLights(mc, pos, 0, model).size();
                int b = RenderProbes.displayLights(mc, pos, 0, alternate).size();
                if (a + b != 1) throw fail("ASSERTION", "Expected exactly one visible display, observed " + a + "/" + b);
                return new long[] {Observations.clientTick(), a};
            });
            if (first < 0) first = sample[0];
            long elapsed = sample[0] - first;
            boolean lit = sample[1] == 1;
            if (lit) on++; else off++;
            for (int phase = phases.nextSetBit(0); phase >= 0; phase = phases.nextSetBit(phase + 1)) {
                if (((elapsed + phase) % period < visible) != lit) phases.clear(phase);
            }
            if (phases.isEmpty()) throw fail("ASSERTION", "Unexpected display phase after " + elapsed + " ticks");
            if (elapsed >= 2L * period && on > 0 && off > 0 && phases.cardinality() == 1)
                return Wire.object("elapsed", elapsed, "visible_samples", on, "alternate_samples", off);
            if (System.nanoTime() >= r.deadline()) throw fail("ASSERTION", "Insufficient display cycle samples");
            tick();
        }
    }

    private JsonObject assertItemDisplayInterpolation(Wire.Request r) {
        requireConnected();
        var values = r.args().getAsJsonArray("models");
        if (values == null || values.isEmpty() || values.size() > 16)
            throw new IllegalArgumentException("Expected 1 to 16 item model IDs");
        Set<String> models = new TreeSet<>();
        for (var value : values) {
            if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isString()
                    || !models.add(Identifier.parse(value.getAsString()).toString()))
                throw new IllegalArgumentException("Expected distinct item model IDs");
        }
        int ticks = Wire.integer(r.args(), "ticks", 2, 200);
        BlockPos pos = r.args().has("pos") ? BlockPos.containing(position(r.args())) : null;
        Map<String, Integer> counts = new TreeMap<>();
        Map<String, List<List<Float>>> observed = new TreeMap<>();
        for (int i = 0; i < ticks; i++) {
            waitTicks(r, 1);
            var samples = ctx.computeOnClient(mc -> RenderProbes.itemRotationSamples(mc, pos, models));
            samples.forEach((model, rotations) -> {
                if (RenderProbes.intermediateRotation(rotations)) {
                    counts.merge(model, 1, Integer::sum);
                    observed.put(model, rotations);
                }
            });
        }
        if (models.stream().anyMatch(model -> counts.getOrDefault(model, 0) < 2))
            throw fail("ASSERTION", "Expected partial-tick rotation on at least two client ticks per model; observed " + counts);
        return Wire.object("interpolated_ticks", counts, "samples", observed);
    }

    private JsonObject assertDisplayMesh(Wire.Request r) {
        requireConnected();
        var a = r.args();
        BlockPos pos = blockPosition(a);
        Identifier model = Identifier.parse(Wire.string(a, "model"));
        Identifier carrierModel = a.has("carrier_model") ? Identifier.parse(Wire.string(a, "carrier_model")) : model;
        int displayRadius = integer(a, "display_radius", 0, 8, 0);
        int count = Wire.integer(a, "count", 0, 512);
        int carriers = integer(a, "carriers", count, 512, count);
        int uvTicks = integer(a, "uv_ticks", 0, 200, 0);
        boolean varyingLight = a.has("varying_light") && a.get("varying_light").getAsBoolean();
        if (varyingLight && count < 2) throw new IllegalArgumentException("Varying light requires multiple submitted meshes");
        JsonArray layers = a.has("layers") ? a.getAsJsonArray("layers") : null;
        if (count == 0 ? layers != null || uvTicks != 0 :
                layers == null || layers.isEmpty() || layers.size() > 32)
            throw new IllegalArgumentException("Expected layers required for a present mesh");
        if (layers != null) for (var value : layers) {
            var layer = value.getAsJsonObject();
            Wire.integer(layer, "quads", 1, 8192);
            Identifier.parse(Wire.string(layer, "texture"));
            if (!layer.has("full_bright") || !layer.get("full_bright").isJsonPrimitive()
                    || !layer.get("full_bright").getAsJsonPrimitive().isBoolean())
                throw new IllegalArgumentException("Expected layer full_bright boolean");
        }
        ctx.runOnClient(mc -> {
            if (!DisplayMeshProbe.installed()) throw blocked("UNSUPPORTED", "Companion mesh submission probe unavailable");
            if (!mc.level.hasChunkAt(pos)) throw blocked("PREREQUISITE", "Chunk not loaded");
            DisplayMeshProbe.start(pos, model, carrierModel, displayRadius);
        });
        try {
            JsonObject before = null, observed = null;
            while (before == null) {
                checkActive(r);
                observed = ctx.computeOnClient(mc -> DisplayMeshProbe.sample());
                if (observed != null && meshMatches(observed, count, carriers, layers)
                        && (!varyingLight || DisplayMeshProbe.varyingLight(observed))) {
                    before = observed;
                } else {
                    if (System.nanoTime() >= r.deadline())
                        throw fail("ASSERTION", "Expected " + count + " submitted meshes from " + carriers + " carriers with layers " + layers
                            + (varyingLight ? " and varying non-emissive light" : "") + "; observed " + observed);
                    tick();
                }
            }
            if (uvTicks == 0) return before;
            for (int i = 0; i < uvTicks; i++) {
                waitTicks(r, 1);
                observed = ctx.computeOnClient(mc -> DisplayMeshProbe.sample());
                if (observed != null && meshMatches(observed, count, carriers, layers)
                        && (!varyingLight || DisplayMeshProbe.varyingLight(observed))
                        && DisplayMeshProbe.uvChanged(before, observed)) {
                    return Wire.object("model", model.toString(), "count", count, "before", before,
                        "after", observed, "observed_change", true);
                }
            }
            throw fail("ASSERTION", "No UV change for the same submitted mesh across client ticks: "
                + before + " -> " + observed);
        } finally {
            ctx.runOnClient(mc -> DisplayMeshProbe.stop());
        }
    }

    private JsonObject assertPlacementPresentation(Wire.Request r) {
        requireConnected();
        if (!r.args().has("visible") || !r.args().get("visible").isJsonPrimitive()
                || !r.args().getAsJsonPrimitive("visible").isBoolean())
            throw new IllegalArgumentException("Expected visible boolean");
        boolean expectedVisible = r.args().get("visible").getAsBoolean();
        int expectedFrame = r.args().has("frame") ? Wire.integer(r.args(), "frame", 0, 15) : -1;
        int minimumActivation = r.args().has("minimum_activation")
                ? Wire.integer(r.args(), "minimum_activation", 0, 10) : 0;
        int maximumActivation = r.args().has("maximum_activation")
                ? Wire.integer(r.args(), "maximum_activation", minimumActivation, 10) : 10;
        boolean requireMeshAlpha = r.args().has("require_mesh_alpha")
                && r.args().get("require_mesh_alpha").getAsBoolean();
        String expectedMeshKey = r.args().has("mesh_key") ? r.args().get("mesh_key").getAsString() : null;
        Boolean expectedPeriodic = r.args().has("periodic") ? r.args().get("periodic").getAsBoolean() : null;
        double alphaTolerance = r.args().has("alpha_tolerance") ? r.args().get("alpha_tolerance").getAsDouble() : 0.005;
        if (!Double.isFinite(alphaTolerance) || alphaTolerance < 0 || alphaTolerance > 0.1)
            throw new IllegalArgumentException("alpha_tolerance must be in 0..0.1");
        JsonObject observed = ctx.computeOnClient(mc -> PlacementPresentationProbe.sample());
        if (!PlacementPresentationProbe.installed()) throw blocked("UNSUPPORTED", "Placement presentation render probe unavailable");
        if (requireMeshAlpha && (observed == null || !observed.has("mesh_alpha")))
            throw fail("ASSERTION", "Expected submitted private-mesh alpha probe; observed " + observed);
        if (observed != null && observed.has("mesh_alpha")) {
            if (expectedMeshKey != null && !expectedMeshKey.equals(observed.get("mesh_key").getAsString()))
                throw fail("ASSERTION", "Unexpected private-mesh key in alpha probe; observed " + observed);
            long meshTime = observed.get("mesh_wall_clock_millis").getAsLong();
            int meshActivation = observed.get("mesh_activation").getAsInt();
            double meshOpacity = observed.get("mesh_opacity").getAsDouble();
            boolean meshPeriodic = observed.get("mesh_periodic").getAsBoolean();
            double meshPhase = Math.floorMod(meshTime, 2500L) / 2500.0;
            double meshWave = meshPeriodic ? 0.55 - 0.2 * Math.cos(2 * Math.PI * meshPhase) : 1.0;
            double expectedMeshPlacementAlpha = meshWave * meshOpacity * meshActivation / 10.0;
            if (Math.abs(observed.get("mesh_placement_alpha").getAsDouble() - expectedMeshPlacementAlpha) > alphaTolerance)
                throw fail("ASSERTION", "Private-mesh placement alpha does not match the client clock; observed " + observed);
            int expectedMeshAlpha = Math.clamp((int)Math.round(observed.get("mesh_base_alpha").getAsInt() * expectedMeshPlacementAlpha), 0, 255);
            if (observed.get("mesh_alpha").getAsInt() != expectedMeshAlpha)
                throw fail("ASSERTION", "Submitted private-mesh vertex alpha does not match the client clock; observed " + observed);
        }
        if (!expectedVisible) {
            if (observed != null && observed.has("visible") && observed.get("visible").getAsBoolean())
                throw fail("ASSERTION", "Placement cue should be hidden; observed " + observed);
            return observed == null ? Wire.object("visible", false) : observed;
        }
        if (observed == null || !observed.has("visible") || !observed.get("visible").getAsBoolean())
            throw fail("ASSERTION", "Expected visible placement cue; observed " + observed);
        if (expectedFrame >= 0 && observed.get("frame").getAsInt() != expectedFrame)
            throw fail("ASSERTION", "Expected direction frame " + expectedFrame + "; observed " + observed);
        if (expectedPeriodic != null && observed.get("periodic").getAsBoolean() != expectedPeriodic)
            throw fail("ASSERTION", "Expected placement periodic opacity " + expectedPeriodic + "; observed " + observed);
        int activation = observed.get("activation").getAsInt();
        if (activation < minimumActivation || activation > maximumActivation)
            throw fail("ASSERTION", "Placement activation outside " + minimumActivation + ".." + maximumActivation + "; observed " + observed);
        long phase = observed.get("phase_millis").getAsLong();
        double opacity = observed.get("opacity").getAsDouble();
        boolean periodic = observed.get("periodic").getAsBoolean();
        double wave = periodic ? 0.55 - 0.2 * Math.cos(2 * Math.PI * phase / 2500.0) : 1.0;
        double expectedAlpha = wave * opacity * activation / 10.0;
        if (Math.abs(observed.get("alpha").getAsDouble() - expectedAlpha) > alphaTolerance)
            throw fail("ASSERTION", "Placement alpha does not match client wall-clock formula; observed " + observed);
        double expectedCueAlpha = expectedAlpha * expectedAlpha;
        if (Math.abs(observed.get("cue_alpha").getAsDouble() - expectedCueAlpha) > alphaTolerance)
            throw fail("ASSERTION", "Placement cue alpha is not the squared ghost alpha; observed " + observed);
        return observed;
    }

    private JsonObject setHudHidden(Wire.Request r) {
        requireConnected();
        if (!r.args().has("hidden") || !r.args().get("hidden").isJsonPrimitive()
                || !r.args().getAsJsonPrimitive("hidden").isBoolean())
            throw new IllegalArgumentException("Expected hidden boolean");
        boolean hidden = r.args().get("hidden").getAsBoolean();
        ctx.runOnClient(mc -> CaptureState.hideHud = hidden);
        return Wire.object("hud_hidden", hidden);
    }

    private JsonObject assertPrivateMesh(Wire.Request r) {
        requireConnected();
        var a = r.args();
        Identifier key = Identifier.parse(Wire.string(a, "key"));
        int count = Wire.integer(a, "count", 0, 1);
        // Exact comparisons against the actual submitted frame, not a
        // duplicate calculation or a packet-receipt observation.
        JsonObject expected = a.has("expected") ? a.getAsJsonObject("expected") : new JsonObject();
        ctx.runOnClient(mc -> {
            if (!PrivateMeshProbe.installed()) throw blocked("UNSUPPORTED", "Private mesh submission probe unavailable");
            PrivateMeshProbe.start(key);
        });
        try {
            JsonObject observed;
            while (true) {
                checkActive(r);
                observed = ctx.computeOnClient(mc -> PrivateMeshProbe.sample());
                if (observed != null && observed.get("count").getAsInt() == count
                        && containsFields(observed, expected)) return observed;
                if (System.nanoTime() >= r.deadline())
                    throw fail("ASSERTION", "Expected private mesh " + key + " count " + count
                            + " and fields " + expected + "; observed " + observed);
                tick();
            }
        } finally {
            ctx.runOnClient(mc -> PrivateMeshProbe.stop());
        }
    }

    private JsonObject assertWorldMesh(Wire.Request r) {
        requireConnected();
        var a = r.args();
        Identifier key = Identifier.parse(Wire.string(a, "key"));
        int count = Wire.integer(a, "count", 0, 1);
        JsonObject expected = a.has("expected") ? a.getAsJsonObject("expected") : new JsonObject();
        ctx.runOnClient(mc -> {
            if (!WorldMeshProbe.installed()) throw blocked("UNSUPPORTED", "World mesh submission probe unavailable");
            WorldMeshProbe.start(key);
        });
        try {
            JsonObject observed;
            while (true) {
                checkActive(r);
                observed = ctx.computeOnClient(mc -> WorldMeshProbe.sample());
                if (observed != null && observed.get("count").getAsInt() == count
                        && containsFields(observed, expected)) return observed;
                if (System.nanoTime() >= r.deadline())
                    throw fail("ASSERTION", "Expected world mesh " + key + " count " + count
                            + " and fields " + expected + "; observed " + observed);
                tick();
            }
        } finally {
            ctx.runOnClient(mc -> WorldMeshProbe.stop());
        }
    }

    private JsonObject assertTimedBlockModel(Wire.Request r) {
        requireConnected();
        var a = r.args();
        BlockPos pos = BlockPos.containing(position(a));
        int count = Wire.integer(a, "count", 0, 1);
        JsonObject expected = a.has("expected") ? a.getAsJsonObject("expected") : new JsonObject();
        float min = a.has("min_scale") ? a.get("min_scale").getAsFloat() : 0;
        float max = a.has("max_scale") ? a.get("max_scale").getAsFloat() : Float.MAX_VALUE;
        ctx.runOnClient(mc -> {
            if (!TimedBlockModelProbe.installed()) throw blocked("UNSUPPORTED", "Timed block model probe unavailable");
            TimedBlockModelProbe.start(pos);
        });
        try {
            while (true) {
                checkActive(r);
                var actual = ctx.computeOnClient(mc -> TimedBlockModelProbe.sample());
                if (actual != null && actual.get("count").getAsInt() == count && containsFields(actual, expected)) {
                    if (count == 0) return actual;
                    float scale = actual.getAsJsonObject("model").get("scale").getAsFloat();
                    if (scale >= min && scale <= max) return actual;
                }
                if (System.nanoTime() >= r.deadline()) throw fail("ASSERTION", "Expected timed model at " + pos
                        + " count " + count + " fields " + expected + " scale " + min + ".." + max + "; observed " + actual);
                tick();
            }
        } finally { ctx.runOnClient(mc -> TimedBlockModelProbe.stop()); }
    }

    private JsonObject assertPonderFrame(Wire.Request r) {
        requireConnected();
        var expected = r.args();
        ctx.runOnClient(mc -> {
            if (!PonderWireProbe.installed(expected.has("parts") || expected.has("contains_parts") || expected.has("effects"))) throw blocked("UNSUPPORTED", "Ponder submission probe unavailable");
            PonderWireProbe.start();
        });
        try {
            while (true) {
                checkActive(r);
                JsonObject observed = ctx.computeOnClient(mc -> PonderWireProbe.sample());
                if (PonderWireProbe.matches(observed, expected)) return observed;
                if (System.nanoTime() >= r.deadline())
                    throw fail("ASSERTION", "Expected Ponder frame " + expected + "; observed " + observed);
                tick();
            }
        } finally {
            ctx.runOnClient(mc -> PonderWireProbe.stop());
        }
    }

    static boolean containsFields(JsonObject observed, JsonObject expected) {
        for (var entry : expected.entrySet()) {
            var value = observed.get(entry.getKey());
            if (value == null) return false;
            if (entry.getValue().isJsonObject()) {
                if (!value.isJsonObject() || !containsFields(value.getAsJsonObject(), entry.getValue().getAsJsonObject()))
                    return false;
            } else if (!entry.getValue().equals(value)) return false;
        }
        return true;
    }

    static boolean meshMatches(JsonObject observed, int count, JsonArray expectedLayers) {
        return meshMatches(observed, count, count, expectedLayers);
    }

    static boolean meshMatches(JsonObject observed, int count, int carriers, JsonArray expectedLayers) {
        if (observed.get("count").getAsInt() != count || observed.get("carriers").getAsInt() != carriers)
            return false;
        if (count == 0) return true;
        for (var entry : observed.getAsJsonObject("meshes").entrySet()) {
            var layers = entry.getValue().getAsJsonArray();
            if (layers.size() != expectedLayers.size()) return false;
            for (int i = 0; i < layers.size(); i++) {
                var actual = layers.get(i).getAsJsonObject();
                var expected = expectedLayers.get(i).getAsJsonObject();
                for (var field : expected.entrySet())
                    if (!field.getValue().equals(actual.get(field.getKey()))) return false;
                if (actual.get("full_bright").getAsBoolean()
                        && actual.get("packed_light").getAsInt() != 0xF000F0) return false;
            }
        }
        return true;
    }

    private JsonObject assertBlockTooltip(Wire.Request r) {
        if (r.args().has("sneaking") && r.args().get("sneaking").getAsBoolean()) {
            KeyMapping key = ctx.computeOnClient(mc -> mc.options.keyShift);
            ctx.getInput().holdKey(key);
            try { return awaitBlockTooltip(r); }
            finally { ctx.getInput().releaseKey(key); }
        }
        return awaitBlockTooltip(r);
    }

    private JsonObject awaitBlockTooltip(Wire.Request r) {
        JsonArray expected = r.args().getAsJsonArray("rows");
        if (expected == null) throw new IllegalArgumentException("rows required");
        while (true) {
            var actual = ctx.computeOnClient(mc -> {
                try {
                    Class<?> type = Class.forName("dev.moddedmc.companion.BlockTooltips");
                    var rows = (List<?>) type.getMethod("drawnRows").invoke(null);
                    return Wire.object("rows", rows);
                } catch (ReflectiveOperationException e) {
                    throw blocked("UNSUPPORTED", "Companion block tooltip observation unavailable");
                }
            });
            if (expected.equals(actual.get("rows"))) return actual;
            checkActive(r);
            if (System.nanoTime() >= r.deadline())
                throw fail("ASSERTION", "Expected HUD rows " + expected + "; observed " + actual);
            tick();
        }
    }

    private JsonObject assertMeasurement(Wire.Request r) {
        JsonObject expected = r.args().getAsJsonObject("expected");
        if (expected == null) throw new IllegalArgumentException("expected measurement required");
        while (true) {
            var actual = ctx.computeOnClient(mc -> {
                try {
                    Class<?> type = Class.forName("dev.moddedmc.companion.MeasurementTools");
                    JsonObject result = Wire.GSON.toJsonTree(type.getMethod("observation").invoke(null)).getAsJsonObject();
                    if (r.args().has("held_model")) {
                        if (mc.player == null || mc.level == null)
                            throw blocked("NOT_CONNECTED", "No play connection");
                        ItemStack stack = r.args().has("offhand") && r.args().get("offhand").getAsBoolean()
                                ? mc.player.getOffhandItem() : mc.player.getMainHandItem();
                        var reference = stack.copy();
                        reference.set(net.minecraft.core.component.DataComponents.ITEM_MODEL,
                                Identifier.parse(r.args().get("held_model").getAsString()));
                        var resolved = itemModelIdentity(mc, stack, mc.player);
                        var model = itemModelIdentity(mc, reference, null);
                        var fallback = itemModelIdentity(mc, stack, null);
                        var original = stack.get(net.minecraft.core.component.DataComponents.ITEM_MODEL);
                        // The local player's model must resolve to the supplied baked variant;
                        // the same stack without its local owner must keep its original model.
                        result.addProperty("held_model_matches", !stack.isEmpty() && resolved != null
                                && model != null && resolved.equals(model));
                        result.addProperty("nonlocal_base_model", original != null
                                && (original.equals(reference.get(net.minecraft.core.component.DataComponents.ITEM_MODEL))
                                    ? Objects.equals(resolved, fallback)
                                    : fallback != null && !fallback.equals(model)));
                    }
                    return result;
                } catch (ReflectiveOperationException e) {
                    throw blocked("UNSUPPORTED", "Companion measurement observation unavailable");
                }
            });
            if (expected.entrySet().stream().allMatch(field -> field.getValue().equals(actual.get(field.getKey())))
                    && (!r.args().has("held_model") || (actual.get("held_model_matches").getAsBoolean()
                    && actual.get("nonlocal_base_model").getAsBoolean()))) return actual;
            checkActive(r);
            if (System.nanoTime() >= r.deadline())
                throw fail("ASSERTION", "Expected measurement " + expected + "; observed " + actual);
            tick();
        }
    }

    private static Object itemModelIdentity(Minecraft mc, ItemStack stack, net.minecraft.world.entity.ItemOwner owner) {
        var state = new net.minecraft.client.renderer.item.TrackingItemStackRenderState();
        mc.getItemModelResolver().updateForTopItem(state, stack, net.minecraft.world.item.ItemDisplayContext.GUI,
                mc.level, owner, 0);
        return state.getModelIdentity();
    }

    private static JsonObject itemContextGeometry(Minecraft mc, ItemStack stack,
            net.minecraft.world.item.ItemDisplayContext context) {
        var state = new net.minecraft.client.renderer.item.ItemStackRenderState();
        mc.getItemModelResolver().updateForTopItem(state, stack, context, mc.level, mc.player, 0);
        var material = state.pickParticleMaterial(RandomSource.create(0));
        if (state.isEmpty() || material == null || material.sprite().contents().name().toString().equals("minecraft:missingno"))
            throw fail("ASSERTION", "Empty or missing baked item model in " + context);
        var bounds = state.getModelBoundingBox();
        return Wire.object("sprite", material.sprite().contents().name().toString(),
                "bounds", List.of(bounds.minX, bounds.minY, bounds.minZ, bounds.maxX, bounds.maxY, bounds.maxZ),
                "block_light", state.usesBlockLight());
    }

    private JsonObject assertHeldModelAnimation(Wire.Request request) {
        requireConnected();
        var id = Identifier.parse(Wire.string(request.args(), "model"));
        int layers = Wire.integer(request.args(), "layers", 2, 16);
        int ticks = Wire.integer(request.args(), "ticks", 2, 60);
        int minRotationStep = integer(request.args(), "min_rotation_step", 0, 180, 0);
        String axis = request.args().has("axis") ? Wire.string(request.args(), "axis") : "z";
        if (!Set.of("x", "y", "z").contains(axis)) throw new IllegalArgumentException("Invalid rotation axis");
        boolean offhand = bool(request.args(), "offhand", false);
        Set<List<Float>> rotations = new HashSet<>();
        List<Float> previous = null;
        double largestStep = 0;
        for (int i = 0; i < ticks; i++) {
            waitTicks(request, 1);
            var rotation = ctx.computeOnClient(mc -> {
                var stack = offhand ? mc.player.getOffhandItem() : mc.player.getMainHandItem();
                if (!id.equals(stack.get(net.minecraft.core.component.DataComponents.ITEM_MODEL)))
                    throw fail("ASSERTION", "Expected held model " + id);
                var state = new net.minecraft.client.renderer.item.ItemStackRenderState();
                var right = mc.player.getMainArm() == net.minecraft.world.entity.HumanoidArm.RIGHT;
                mc.getItemModelResolver().updateForLiving(state, stack,
                        right != offhand ? net.minecraft.world.item.ItemDisplayContext.FIRST_PERSON_RIGHT_HAND
                                : net.minecraft.world.item.ItemDisplayContext.FIRST_PERSON_LEFT_HAND, mc.player);
                try {
                    return RenderProbes.lastItemLayerRotation(state, layers, axis);
                } catch (ReflectiveOperationException error) {
                    throw blocked("UNSUPPORTED", "Held item layer transform unavailable");
                }
            });
            if (rotation.isEmpty()) throw fail("ASSERTION", "Expected " + layers + " held item layers");
            rotations.add(rotation);
            if (previous != null) {
                double dot = previous.get(0) * rotation.get(0) + previous.get(1) * rotation.get(1);
                largestStep = Math.max(largestStep, Math.toDegrees(Math.acos(Math.clamp(dot, -1, 1))));
            }
            previous = rotation;
        }
        if (rotations.size() < 2) throw fail("ASSERTION", "Held item layer did not rotate");
        if (largestStep < minRotationStep)
            throw fail("ASSERTION", "Held item layer rotated only " + largestStep + " degrees per tick");
        return Wire.object("layers", layers, "distinct_rotations", rotations.size(), "largest_step", largestStep);
    }

    private JsonObject heldItemState(JsonObject args) {
        requireConnected();
        boolean offhand = bool(args, "offhand", false);
        int minWidth = integer(args, "min_bar_width", 0, 13, 0);
        int maxWidth = integer(args, "max_bar_width", 0, 13, 13);
        return ctx.computeOnClient(mc -> {
            var stack = offhand ? mc.player.getOffhandItem() : mc.player.getMainHandItem();
            var state = new net.minecraft.client.renderer.item.ItemStackRenderState();
            var right = mc.player.getMainArm() == net.minecraft.world.entity.HumanoidArm.RIGHT;
            mc.getItemModelResolver().updateForLiving(state, stack,
                    right != offhand ? net.minecraft.world.item.ItemDisplayContext.FIRST_PERSON_RIGHT_HAND
                            : net.minecraft.world.item.ItemDisplayContext.FIRST_PERSON_LEFT_HAND, mc.player);
            var gui = new net.minecraft.client.renderer.item.ItemStackRenderState();
            mc.getItemModelResolver().updateForLiving(gui, stack, net.minecraft.world.item.ItemDisplayContext.GUI, mc.player);
            int width = stack.getBarWidth();
            if (width < minWidth || width > maxWidth) {
                throw fail("ASSERTION", "Held item bar width " + width + " outside [" + minWidth + ", " + maxWidth + "]");
            }
            try {
                return Wire.object("layers", RenderProbes.itemLayerCount(state), "gui_layers", RenderProbes.itemLayerCount(gui),
                        "gui_sprites", RenderProbes.itemSprites(gui),
                        "body_rotation", RenderProbes.bodyRotation(state), "attachment_center_px", RenderProbes.attachmentCenter(state),
                        "bar_visible", stack.isBarVisible(), "bar_width", width, "bar_color", stack.getBarColor());
            } catch (ReflectiveOperationException error) {
                throw blocked("UNSUPPORTED", "Held item render state unavailable");
            }
        });
    }

    private JsonObject assertItemMesh(JsonObject args) {
        requireConnected();
        var id = Identifier.parse(Wire.string(args, "item"));
        if (!args.has("mesh")) throw new IllegalArgumentException("Expected mesh identifier or null");
        String mesh = args.get("mesh").isJsonNull() ? null : Identifier.parse(Wire.string(args, "mesh")).toString();
        int quads = Wire.integer(args, "quads", 0, 8192);
        String contextName = Wire.string(args, "context");
        var context = Arrays.stream(net.minecraft.world.item.ItemDisplayContext.values())
                .filter(value -> value.getSerializedName().equals(contextName))
                .findFirst().orElseThrow(() -> new IllegalArgumentException("Unknown display context " + contextName));
        return ctx.computeOnClient(mc -> {
            var stack = mc.player.getMainHandItem();
            if (stack.isEmpty() || !id.equals(stack.get(net.minecraft.core.component.DataComponents.ITEM_MODEL)))
                throw fail("ASSERTION", "Expected held item " + id);
            var state = new net.minecraft.client.renderer.item.ItemStackRenderState();
            mc.getItemModelResolver().updateForTopItem(state, stack, context, mc.level, mc.player, 0);
            try {
                var result = InventoryMeshProbe.describe(state);
                if (!Objects.equals(mesh, result.get("mesh").isJsonNull() ? null : result.get("mesh").getAsString())
                        || result.get("quads").getAsInt() != quads)
                    throw fail("ASSERTION", "Expected mesh " + mesh + " with " + quads + " quads; observed " + result);
                result.addProperty("context", contextName);
                return result;
            } catch (ReflectiveOperationException error) {
                throw blocked("UNSUPPORTED", "Inventory mesh render-layer probe unavailable: " + error);
            }
        });
    }

    private JsonObject assertItemContext(JsonObject args) {
        requireConnected();
        var id = Identifier.parse(Wire.string(args, "item"));
        var expected = Identifier.parse(Wire.string(args, "expected"));
        var different = Identifier.parse(Wire.string(args, "different"));
        String contextName = Wire.string(args, "context");
        var context = Arrays.stream(net.minecraft.world.item.ItemDisplayContext.values())
                .filter(value -> value.getSerializedName().equals(contextName))
                .findFirst().orElseThrow(() -> new IllegalArgumentException("Unknown display context " + contextName));
        String slot = Wire.string(args, "slot");
        return ctx.computeOnClient(mc -> {
            ItemStack stack = switch (slot) {
                case "hand" -> mc.player.getMainHandItem();
                case "head" -> mc.player.getItemBySlot(net.minecraft.world.entity.EquipmentSlot.HEAD);
                default -> throw new IllegalArgumentException("Expected hand or head slot");
            };
            var original = stack.get(net.minecraft.core.component.DataComponents.ITEM_MODEL);
            if (stack.isEmpty() || !id.equals(original))
                throw fail("ASSERTION", "Expected registered item " + id + "; observed " + original);
            var reference = stack.copy();
            reference.set(net.minecraft.core.component.DataComponents.ITEM_MODEL, expected);
            var match = itemContextGeometry(mc, reference, context);
            reference.set(net.minecraft.core.component.DataComponents.ITEM_MODEL, different);
            var other = itemContextGeometry(mc, reference, context);
            var actual = itemContextGeometry(mc, stack, context);
            if (match.equals(other))
                throw fail("ASSERTION", "Reference models are not distinct in " + context);
            if (!match.equals(actual))
                throw fail("ASSERTION", "Registered item did not resolve to " + expected + " in " + context);
            var result = Wire.object("item", original.toString(), "context", context.getSerializedName(),
                    "reference", expected.toString(), "geometry", actual, "distinct", true);
            if (args.has("glint_texture")) {
                var state = new net.minecraft.client.renderer.item.ItemStackRenderState();
                mc.getItemModelResolver().updateForTopItem(state, stack, context, mc.level, mc.player, 0);
                try {
                    var textures = RenderProbes.glintTextures(state);
                    String expectedTexture = Wire.string(args, "glint_texture");
                    if (!textures.equals(Set.of(expectedTexture)))
                        throw fail("ASSERTION", "Expected glint " + expectedTexture + "; observed " + textures);
                    result.add("glint_textures", Wire.GSON.toJsonTree(textures));
                } catch (ReflectiveOperationException error) {
                    throw blocked("UNSUPPORTED", "Held item glint material probe unavailable: " + error);
                }
            }
            return result;
        });
    }

    private JsonObject assertFluidBoxes(JsonObject a) {
        requireConnected();
        BlockPos pos = BlockPos.containing(position(a));
        int count = Wire.integer(a, "count", 0, 16);
        try {
            var observed = ctx.computeOnClient(mc -> {
                if (!mc.level.hasChunkAt(pos)) throw blocked("PREREQUISITE", "Chunk not loaded");
                return RenderProbes.fluidBoxes(mc, pos);
            });
            if (observed.get("segments").getAsInt() != count)
                throw fail("ASSERTION", "Expected " + count + " fluid segments; observed " + observed);
            if (a.has("sprites") && !a.get("sprites").equals(observed.get("sprites")))
                throw fail("ASSERTION", "Fluid sprite mismatch: " + observed);
            if (a.has("min_sky_light")) {
                int minSky = Wire.integer(a, "min_sky_light", 0, 15);
                for (var light : observed.getAsJsonArray("sky_lights"))
                    if (light.getAsInt() < minSky)
                        throw fail("ASSERTION", "Insufficient fluid skylight: " + observed);
            }
            if (a.has("height")) {
                float expected = a.get("height").getAsFloat();
                for (var height : observed.getAsJsonArray("heights"))
                    if (Math.abs(height.getAsFloat() - expected) > 0.0001f)
                        throw fail("ASSERTION", "Fluid height mismatch: " + observed);
            }
            if (a.has("widths")) {
                var expected = a.getAsJsonArray("widths");
                var actual = observed.getAsJsonArray("widths");
                if (expected.size() != actual.size()) throw fail("ASSERTION", "Fluid width count mismatch");
                for (int i = 0; i < expected.size(); i++)
                    if (Math.abs(expected.get(i).getAsFloat() - actual.get(i).getAsFloat()) > 0.0001f)
                        throw fail("ASSERTION", "Fluid width mismatch: " + observed);
            }
            return observed;
        } catch (ReflectiveOperationException e) {
            throw blocked("UNSUPPORTED", "Companion fluid geometry observation unavailable");
        }
    }

    /** Observe the actual negotiated client cache, not a server NBT query. */
    private JsonObject assertEntityEffect(Wire.Request r) {
        requireConnected();
        var args = r.args();
        JsonElement key = args.get("entity");
        if (key == null || !key.isJsonPrimitive()) throw new IllegalArgumentException("Expected entity id");
        Integer id = key.getAsJsonPrimitive().isNumber()
            ? Wire.integer(args, "entity", 0, Integer.MAX_VALUE) : null;
        String uuid = id == null ? UUID.fromString(Wire.string(args, "entity")).toString() : null;
        Identifier effect = Identifier.parse(Wire.string(args, "effect"));
        int expected = Wire.integer(args, "amplifier", -1, 255);
        JsonObject observed = null;
        while (true) {
            checkActive(r);
            try {
                observed = ctx.computeOnClient(mc -> {
                    Entity entity = RenderProbes.entity(mc, uuid, id);
                    if (entity == null) return null;
                    Class<?> type = Class.forName("dev.moddedmc.companion.TrackedCustomEffects");
                    int amplifier = (int) type.getMethod("amplifier", Entity.class, Identifier.class)
                            .invoke(null, entity, effect);
                    return Wire.object("entity", entity.getUUID().toString(), "runtime_id", entity.getId(),
                            "effect", effect.toString(), "amplifier", amplifier);
                });
            } catch (ReflectiveOperationException e) {
                throw blocked("UNSUPPORTED", "Companion tracked effect observation unavailable");
            }
            if (observed != null && observed.get("amplifier").getAsInt() == expected) return observed;
            if (System.nanoTime() >= r.deadline())
                throw fail("ASSERTION", "Expected tracked effect amplifier " + expected + "; observed " + observed);
            tick();
        }
    }

    private JsonObject assertRenderer(Wire.Request r) {
        requireConnected();
        JsonElement key = r.args().get("entity");
        if (key == null || !key.isJsonPrimitive()) throw new IllegalArgumentException("Expected entity id");
        Integer id = key.getAsJsonPrimitive().isNumber()
            ? Wire.integer(r.args(), "entity", 0, Integer.MAX_VALUE) : null;
        String uuid = id == null ? UUID.fromString(Wire.string(r.args(), "entity")).toString() : null;
        String expected = r.args().has("expected") ? Wire.string(r.args(), "expected") : null;
        while (true) {
            checkActive(r);
            JsonObject observed;
            try {
                observed = ctx.computeOnClient(mc -> {
                    Entity entity = RenderProbes.entity(mc, uuid, id);
                    return entity == null ? null : RenderProbes.renderer(mc, entity);
                });
            } catch (ReflectiveOperationException e) {
                throw blocked("UNSUPPORTED", "Companion renderer observation unavailable");
            }
            if (observed != null && (expected == null || expected.equals(observed.get("renderer").getAsString())))
                return observed;
            if (System.nanoTime() >= r.deadline())
                throw fail("ASSERTION", "Renderer did not match: " + expected + "; observed " + observed);
            tick();
        }
    }
    private JsonObject assertRenderStateChanges(Wire.Request r) {
        requireConnected();
        BlockPos pos = blockPosition(r.args());
        if (!Wire.string(r.args(), "property").equals("rotation"))
            throw blocked("UNSUPPORTED", "Only extracted display rotation is exposed");
        int ticks = Wire.integer(r.args(), "ticks", 1, 100000);
        var before = ctx.computeOnClient(mc -> RenderProbes.rotations(mc, pos));
        if (before.isEmpty()) throw blocked("PREREQUISITE", "No extracted display render state at position");
        for (int i = 0; i < ticks; i++) {
            waitTicks(r, 1);
            var after = ctx.computeOnClient(mc -> RenderProbes.rotations(mc, pos));
            if (RenderProbes.changed(before, after))
                return Wire.object("before", before, "after", after, "observed_change", true);
        }
        throw fail("ASSERTION", "Display rotation did not change within requested ticks");
    }
    private JsonObject entityPresentation(Wire.Request r) {
        requireConnected();
        var args = r.args();
        JsonElement key = args.get("entity");
        if (key == null || !key.isJsonPrimitive()) throw new IllegalArgumentException("Expected entity id");
        Integer id = key.getAsJsonPrimitive().isNumber()
            ? Wire.integer(args, "entity", 0, Integer.MAX_VALUE) : null;
        String uuid = id == null ? UUID.fromString(Wire.string(args, "entity")).toString() : null;
        JsonObject expected = args.has("expected") ? args.getAsJsonObject("expected") : new JsonObject();
        JsonObject ranges = args.has("ranges") ? args.getAsJsonObject("ranges") : new JsonObject();
        validateRanges(ranges);
        JsonObject observed = null;
        try {
            boolean started = false;
            while (System.nanoTime() < r.deadline()) {
                checkActive(r);
                if (!started) {
                    started = ctx.computeOnClient(mc -> {
                        Entity entity = RenderProbes.entity(mc, uuid, id);
                        if (entity == null) return false;
                        EntityPresentationProbe.start(entity);
                        return true;
                    });
                } else {
                    String error = ctx.computeOnClient(mc -> EntityPresentationProbe.error());
                    if (error != null) throw blocked("PREREQUISITE", error);
                    var sample = ctx.computeOnClient(mc -> EntityPresentationProbe.sample());
                    if (sample != null) {
                        observed = sample;
                        if (matchesPresentation(sample, expected, ranges)) return sample;
                    }
                }
                tick();
            }
            if (observed == null) throw blocked("PREREQUISITE", "No completed world frame for requested entity");
            throw fail("ASSERTION", "Entity presentation did not match " + expected + " / " + ranges
                + "; observed " + observed);
        } finally {
            ctx.runOnClient(mc -> EntityPresentationProbe.stop());
        }
    }

    private JsonObject entityBounds(Wire.Request r) {
        requireConnected();
        var a = r.args();
        JsonElement key = a.get("entity");
        if (key == null || key.isJsonNull()) throw new IllegalArgumentException("Expected entity selector");
        var cell = key.isJsonObject() ? key.getAsJsonObject() : null;
        BlockPos pos = cell == null ? null : BlockPos.containing(position(cell));
        String type = cell == null ? null : Identifier.parse(Wire.string(cell, "type")).toString();
        Integer id = key.isJsonPrimitive() && key.getAsJsonPrimitive().isNumber()
                ? Wire.integer(a, "entity", Integer.MIN_VALUE, Integer.MAX_VALUE) : null;
        String uuid = cell == null && id == null ? UUID.fromString(Wire.string(a, "entity")).toString() : null;
        JsonObject expected = a.has("expected") ? a.getAsJsonObject("expected") : new JsonObject();
        JsonObject ranges = a.has("ranges") ? a.getAsJsonObject("ranges") : new JsonObject();
        validateRanges(ranges);
        JsonObject observed = null;
        while (System.nanoTime() < r.deadline()) {
            checkActive(r);
            var sample = ctx.computeOnClient(mc -> {
                if (mc.level == null) return null;
                Entity entity = pos == null ? RenderProbes.entity(mc, uuid, id)
                        : SpatialProbes.uniqueEntityInCell(mc, pos, type);
                return entity == null || entity.isRemoved() ? null : SpatialProbes.bounds(mc, entity);
            });
            if (sample != null) {
                observed = sample;
                if (matchesPresentation(sample, expected, ranges)) return sample;
            }
            tick();
        }
        if (observed == null) {
            if (pos != null) throw blocked("PREREQUISITE", "No unique tracked " + type + " in requested cell: "
                + ctx.computeOnClient(mc -> SpatialProbes.cellDiagnostic(mc, pos, type)));
            throw blocked("PREREQUISITE", "Requested entity is not tracked by the client: " + key);
        }
        throw fail("ASSERTION", "Entity bounds did not match " + expected + " / " + ranges + "; observed " + observed);
    }

    private JsonObject assertPick(Wire.Request r) {
        requireConnected();
        var a = r.args();
        JsonElement expected = a.get("expected");
        if (expected == null || (!expected.isJsonObject() && !expected.isJsonNull()))
            throw new IllegalArgumentException("Expected target object or null for a miss");
        JsonObject ranges = a.has("ranges") ? a.getAsJsonObject("ranges") : new JsonObject();
        validateRanges(ranges);
        if (expected.isJsonNull() && !ranges.isEmpty()) throw new IllegalArgumentException("Miss has no numeric fields");
        JsonObject observed = null;
        int stable = 0;
        while (System.nanoTime() < r.deadline()) {
            checkActive(r);
            observed = ctx.computeOnClient(mc -> SpatialProbes.hasPick(mc) ? cameraObservation(mc) : new JsonObject());
            JsonElement target = observed.get("target");
            boolean matches = target != null && (expected.isJsonNull() ? target.isJsonNull()
                : target.isJsonObject() && matchesPresentation(target.getAsJsonObject(), expected.getAsJsonObject(), ranges));
            stable = matches ? stable + 1 : 0;
            if (stable >= 3) return observed;
            tick();
        }
        throw fail("ASSERTION", "Pick did not match " + expected + " / " + ranges + "; observed " + observed);
    }

    private static void validateRanges(JsonObject ranges) {
        for (var entry : ranges.entrySet()) {
            var range = entry.getValue().getAsJsonArray();
            if (range.size() != 2 || number(range.get(0)) > number(range.get(1)))
                throw new IllegalArgumentException("Expected inclusive numeric range");
        }
    }

    static boolean matchesPresentation(JsonObject sample, JsonObject expected, JsonObject ranges) {
        for (var entry : expected.entrySet())
            if (!entry.getValue().equals(sample.get(entry.getKey()))) return false;
        for (var entry : ranges.entrySet()) {
            JsonElement value = sample.get(entry.getKey());
            if (value == null || !value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber()) return false;
            var range = entry.getValue().getAsJsonArray();
            double n = number(value);
            if (n < number(range.get(0)) || n > number(range.get(1))) return false;
        }
        return true;
    }
    private JsonObject execute(Wire.Request r) throws IOException {
        JsonObject a = r.args();
        return switch (r.command()) {
            case "ping" -> state();
            case "join" -> {
                if (!Wire.string(a, "host").equals("127.0.0.1")) throw new IllegalArgumentException("Loopback only");
                yield join(r, Wire.integer(a, "port", 1, 65535));
            }
            case "reconnect" -> {
                if (lastPort == 0) throw blocked("PREREQUISITE", "No previous join");
                disconnect(); yield join(r, lastPort);
            }
            case "disconnect" -> { disconnect(); yield state(); }
            case "wait_resource_pack" -> waitResourcePack(r);
            case "reload_resources" -> {
                requireConnected();
                var reload = ctx.computeOnClient(Minecraft::reloadResourcePacks);
                while (!reload.isDone()) {
                    checkActive(r);
                    if (System.nanoTime() >= r.deadline()) throw fail("ASSERTION", "Resource reload did not finish");
                    tick();
                }
                reload.join();
                yield waitResourcePack(r);
            }
            case "wait_ticks" -> {
                int n = Wire.integer(a, "ticks", 0, 100000); waitTicks(r, n);
                yield Wire.object("elapsed_ticks", n);
            }
            case "arm_player_teleport" -> {
                requireConnected();
                if (a.has("riding") && (!a.get("riding").isJsonPrimitive()
                        || !a.getAsJsonPrimitive("riding").isBoolean()))
                    throw new IllegalArgumentException("Expected actual riding boolean");
                Boolean riding = a.has("riding") ? a.get("riding").getAsBoolean() : null;
                if (riding != null) {
                    while (!ctx.computeOnClient(mc -> mc.player != null && mc.player.isPassenger() == riding)) {
                        checkActive(r);
                        if (System.nanoTime() >= r.deadline())
                            throw fail("ASSERTION", "Actual local player riding preimage was not ready");
                        tick();
                    }
                }
                yield ctx.computeOnClient(mc -> Observations.armPlayerTeleport(mc, riding));
            }
            case "assert_player_teleport" -> {
                requireConnected();
                Vec3 target = position(a);
                if (!a.has("riding") || !a.get("riding").isJsonPrimitive()
                        || !a.getAsJsonPrimitive("riding").isBoolean())
                    throw new IllegalArgumentException("Expected actual riding boolean");
                boolean riding = a.get("riding").getAsBoolean();
                var receipt = ctx.computeOnClient(Observations::playerTeleportSnapshot);
                if (receipt == null) throw new IllegalStateException("No player teleport observation armed");
                try {
                    while (!receipt.finished()) {
                        checkActive(r);
                        if (System.nanoTime() >= r.deadline())
                            throw fail("ASSERTION", "No actual player teleport receipt");
                        tick();
                        receipt = ctx.computeOnClient(Observations::playerTeleportSnapshot);
                        if (receipt == null) throw fail("ASSERTION", "Player teleport observation was cleared");
                    }
                    // Before returning evidence, recheck the live client identity on its own thread.
                    receipt = ctx.computeOnClient(Observations::playerTeleportSnapshot);
                    if (receipt == null) throw fail("ASSERTION", "Player teleport observation was cleared");
                    if (receipt.error() != null) throw fail("ASSERTION", receipt.error());
                    var sample = receipt.sample();
                    if (!sample.matches(target.x, target.y, target.z, riding))
                        throw fail("ASSERTION", "Actual player teleport did not match " + target + " / riding="
                                + riding + "; observed " + receipt.evidence());
                    yield receipt.evidence();
                } finally {
                    Observations.clearPlayerTeleport();
                }
            }
            case "arm_landing" -> {
                requireConnected();
                if (!a.has("pos") || !a.get("pos").isJsonArray() || !a.has("crouching"))
                    throw new IllegalArgumentException("Expected landing pad and crouching");
                Vec3 pad = position(a);
                var landing = new LandingObservation(pad.x, pad.y, pad.z, bool(a, "crouching", false));
                ctx.runOnClient(mc -> Observations.armLanding(mc, landing));
                yield Wire.object("armed", true);
            }
            case "landing_trace" -> {
                var trace = Observations.landingSnapshot();
                if (trace == null) throw new IllegalStateException("No landing observation armed");
                yield trace.evidence();
            }
            case "assert_landing" -> {
                requireConnected();
                double min = number(a.get("min_rise")), max = number(a.get("max_rise"));
                if (min < 0 || max < min || max > 16) throw new IllegalArgumentException("Invalid rebound range");
                if (Observations.landingSnapshot() == null)
                    throw new IllegalStateException("No landing observation armed");
                try {
                    LandingObservation.Snapshot trace;
                    while ((trace = Observations.finishedLanding()) == null) {
                        checkActive(r);
                        if (System.nanoTime() >= r.deadline())
                            throw fail("ASSERTION", "Landing observation did not finish");
                        tick();
                    }
                    if (trace.error() != null) throw fail("ASSERTION", trace.error());
                    double rise = trace.peakRise();
                    if (rise < min || rise > max)
                        throw fail("ASSERTION", "Measured rebound " + rise + " outside [" + min + ", " + max + "]");
                    if (min > 0 && trace.peakUpwardVelocity() <= 0)
                        throw fail("ASSERTION", "No positive observed vertical velocity during rebound");
                    yield trace.evidence();
                } finally {
                    Observations.clearLanding();
                }
            }
            case "wait_position" -> {
                requireConnected();
                Vec3 target = position(a);
                double tolerance = a.has("tolerance") ? number(a.get("tolerance")) : 0.1;
                if (tolerance < 0) throw new IllegalArgumentException("Invalid tolerance");
                while (!ctx.computeOnClient(mc -> mc.player != null && mc.player.position().distanceTo(target) <= tolerance)) {
                    checkActive(r);
                    if (System.nanoTime() >= r.deadline()) throw fail("ASSERTION",
                        "Position did not match " + target + " within " + tolerance + ", observed " + playerPosition());
                    tick();
                }
                yield playerPosition();
            }
            case "look_at" -> { look(a); waitTicks(r, 1); yield camera(); }
            case "predict_interaction" -> {
                requireConnected();
                var hand = switch (Wire.string(a, "hand")) {
                    case "main" -> net.minecraft.world.InteractionHand.MAIN_HAND;
                    case "off" -> net.minecraft.world.InteractionHand.OFF_HAND;
                    default -> throw new IllegalArgumentException("Expected main or off hand");
                };
                yield ctx.computeOnClient(mc -> {
                    if (!(mc.hitResult instanceof net.minecraft.world.phys.EntityHitResult hit)
                            || !(hit.getEntity() instanceof net.minecraft.world.entity.Interaction actor)
                            || mc.player == null) {
                        throw fail("ASSERTION", "Expected an Interaction entity at the current pick");
                    }
                    // Interaction.interact on the client is prediction only; the network
                    // packet is sent by the game mode, not by this method.
                    var result = actor.interact(mc.player, hand, hit.getLocation().subtract(actor.position()));
                    return Wire.object("consumes", result.consumesAction(), "pass",
                            result == net.minecraft.world.InteractionResult.PASS);
                });
            }
            case "camera" -> fixedCamera(r);
            case "wait_chunks" -> waitChunks(r);
            case "bind_key" -> {
                requireConnected();
                if (!heldKeys.isEmpty()) throw new IllegalArgumentException("Release held mappings before rebinding");
                String name = Wire.string(a, "mapping");
                String expected = a.has("expected") ? Wire.string(a, "expected") : null;
                var key = InputConstants.getKey(Wire.string(a, "key"));
                yield ctx.computeOnClient(mc -> {
                    var mapping = mapping(mc, name);
                    String previous = mapping.saveString();
                    if (expected != null && !previous.equals(expected)) {
                        throw fail("ASSERTION", "Expected " + expected + " for " + name + ", got " + previous);
                    }
                    mapping.setKey(key);
                    KeyMapping.resetMapping();
                    mc.options.save();
                    return Wire.object("mapping", name, "previous", previous, "key", mapping.saveString());
                });
            }
            case "set_control_key" -> {
                requireConnected();
                boolean down = bool(a, "down", false);
                ctx.runOnClient(mc -> ControlKey.set(down));
                yield Wire.object("down", down);
            }
            case "move", "jump", "sneak", "use", "attack", "key_press" -> {
                requireConnected();
                KeyMapping key = ctx.computeOnClient(mc -> switch (r.command()) {
                    case "move" -> switch (Wire.string(a, "direction")) {
                        case "forward" -> mc.options.keyUp;
                        case "back" -> mc.options.keyDown;
                        case "left" -> mc.options.keyLeft;
                        case "right" -> mc.options.keyRight;
                        default -> throw new IllegalArgumentException("Invalid direction");
                    };
                    case "jump" -> mc.options.keyJump;
                    case "sneak" -> mc.options.keyShift;
                    case "use" -> mc.options.keyUse;
                    case "attack" -> mc.options.keyAttack;
                    default -> mapping(mc, Wire.string(a, "mapping"));
                });
                int duration = integer(a, "ticks", 1, 100000, 1);
                String phase = a.has("phase") ? Wire.string(a, "phase") : "tap";
                boolean sneaking = bool(a, "sneaking", false);
                if (sneaking && (!phase.equals("tap") || !(r.command().equals("use") || r.command().equals("attack")))) {
                    throw new IllegalArgumentException("Sneaking requires a use or attack tap");
                }
                switch (phase) {
                    case "tap" -> {
                        if (heldKeys.contains(key)) throw new IllegalArgumentException("Mapping already held");
                        if (sneaking) holdWhileSneaking(r, key, duration);
                        else hold(r, key, duration);
                    }
                    case "hold" -> {
                        if (!heldKeys.add(key)) throw new IllegalArgumentException("Mapping already held");
                        ctx.getInput().holdKey(key);
                        try { waitTicks(r, duration); }
                        catch (RuntimeException e) {
                            heldKeys.remove(key);
                            ctx.getInput().releaseKey(key);
                            throw e;
                        }
                    }
                    case "release" -> {
                        if (!heldKeys.remove(key)) throw new IllegalArgumentException("Mapping not held");
                        ctx.getInput().releaseKey(key);
                        waitTicks(r, duration);
                    }
                    default -> throw new IllegalArgumentException("Invalid input phase");
                }
                JsonObject result = playerPosition();
                result.addProperty("ticks", duration);
                result.addProperty("mapping", key.getName());
                result.addProperty("phase", phase);
                yield result;
            }
            case "hotbar_select" -> {
                requireConnected();
                int slot = Wire.integer(a, "slot", 0, 8);
                hold(r, ctx.computeOnClient(mc -> mc.options.keyHotbarSlots[slot]), 1);
                int selected = ctx.computeOnClient(mc -> {
                    if (mc.player == null || mc.gameMode == null || mc.getConnection() == null) {
                        throw blocked("NOT_CONNECTED", "No play connection");
                    }
                    int actual = mc.player.getInventory().getSelectedSlot();
                    if (actual != slot) throw fail("ASSERTION", "Hotbar selection did not change");
                    // The key can be reflected locally before the ordinary carried sync. Flush
                    // only vanilla's own method, not another game tick or synthetic slot packet.
                    // This is an outbound, not server, receipt.
                    ((GameModeAccess) (Object) mc.gameMode).testkitSyncCarriedItem();
                    return actual;
                });
                yield Wire.object("slot", selected);
            }
            case "open_screen" -> {
                requireConnected();
                ctx.runOnClient(mc -> {
                    switch (Wire.string(a, "screen")) {
                        case "inventory" -> mc.gui.setScreen(new InventoryScreen(mc.player));
                        case "chat" -> mc.gui.setScreen(new ChatScreen("", false));
                        case "pause" -> mc.gui.setScreen(new PauseScreen(true));
                        case "advancements" -> {
                            var advancements = mc.getConnection().getAdvancements();
                            var requested = a.has("tab") ? advancements.tree().get(Identifier.parse(Wire.string(a, "tab"))) : null;
                            if (a.has("tab") && (requested == null || !requested.isRoot()))
                                throw new IllegalArgumentException("Unknown advancement tab");
                            mc.gui.setScreen(new AdvancementsScreen(advancements));
                            // The screen builds its tabs and picks a default during initialization.
                            if (requested != null) advancements.setSelectedTab(requested.holder(), true);
                        }
                        default -> throw new IllegalArgumentException("Unsupported screen");
                    }
                });
                yield readScreen(a);
            }
            case "close_screen" -> {
                ctx.runOnClient(mc -> { if (mc.gui.screen() != null) mc.gui.screen().onClose(); });
                JsonObject result = readScreen(a);
                if (!result.get("class").isJsonNull()) throw fail("ASSERTION", "Screen did not close");
                result.add("screen", JsonNull.INSTANCE);
                yield result;
            }
            case "read_screen" -> readScreen(a);
            case "read_tag" -> {
                String registry = Wire.string(a, "registry");
                Identifier tag = Identifier.parse(Wire.string(a, "tag"));
                yield ctx.computeOnClient(mc -> {
                    if (mc.level == null) throw blocked("NOT_CONNECTED", "No client world");
                    var access = mc.level.registryAccess();
                    return switch (registry) {
                        case "item" -> readTag(access.lookupOrThrow(Registries.ITEM), tag, a);
                        case "block" -> readTag(access.lookupOrThrow(Registries.BLOCK), tag, a);
                        default -> throw new IllegalArgumentException("Expected item or block registry");
                    };
                });
            }
            case "assert_chat" -> {
                String text = Wire.string(a, "text");
                if (text.isBlank()) throw new IllegalArgumentException("Empty chat text");
                String matched = ctx.computeOnClient(mc -> ((ChatComponentAccess) mc.gui.hud.getChat()).testkitMessages()
                    .stream().map(message -> message.content().getString())
                    .filter(message -> message.contains(text)).findFirst().orElse(null));
                if (matched == null) throw fail("ASSERTION", "Chat did not contain " + text);
                yield Wire.object("message", matched);
            }
            case "read_action_bar" -> ctx.computeOnClient(mc -> {
                var hud = (HudOverlayAccess) mc.gui.hud;
                var message = hud.testkitOverlayTime() > 0 ? hud.testkitOverlayMessage() : null;
                var spans = new JsonArray();
                if (message != null) {
                    message.visitWithoutResult((style, text) -> {
                        if (!text.isEmpty()) {
                            var color = style.getColor();
                            spans.add(Wire.object("text", text, "rgb", color == null ? null : color.getValue()));
                        }
                        return Optional.empty();
                    }, net.minecraft.network.chat.Style.EMPTY);
                }
                return Wire.object("message", message == null ? "" : message.getString(),
                    "span_count", spans.size(), "spans", spans);
            });
            case "screen_move" -> {
                ctx.runOnClient(mc -> {
                    Screen screen = mc.gui.screen();
                    if (screen == null) throw blocked("PREREQUISITE", "No open screen");
                    int x = screen.width / 2 + integer(a, "dx", -screen.width / 2, (screen.width - 1) / 2, 0);
                    int y = screen.height / 2 + integer(a, "dy", -screen.height / 2, (screen.height - 1) / 2, 0);
                    // Explicitly opt into the pointer the renderer reads for hover
                    // captures; legacy moves still dispatch only the screen event.
                    if (bool(a, "rendered", false)) positionPointer(mc, x, y);
                    screen.mouseMoved(x, y);
                });
                waitTicks(r, 1);
                yield readScreen(a);
            }
            case "screen_key" -> {
                String key = Wire.string(a, "key");
                if (key.startsWith("key.keyboard.")) {
                    var binding = InputConstants.getKey(key);
                    if (binding.getType() != InputConstants.Type.KEYBOARD || binding.getValue() < 0)
                        throw new IllegalArgumentException("Unsupported keyboard key");
                    if (a.has("slot")) {
                        targetSlot(Wire.integer(a, "slot", 0, Integer.MAX_VALUE));
                        waitTicks(r, 2);
                    }
                    var event = new KeyEvent(binding.getValue(), 0, 0, false);
                    ctx.runOnClient(mc -> {
                        if (mc.gui.screen() == null) throw fail("ASSERTION", "No active screen");
                        // Exercise the real keyboard handler, including companion
                        // screen-scoped bindings, rather than invoking the action.
                        mc.keyboardHandler.keyPress(mc.getWindow().handle(), 1, event);
                        mc.keyboardHandler.keyPress(mc.getWindow().handle(), 0, event);
                    });
                    waitTicks(r, 1);
                    yield readScreen(a);
                }
                var event = switch (key) {
                    case "tab" -> new KeyEvent(InputConstants.KEY_TAB, InputConstants.KEYCODE_TAB, 0, false);
                    case "enter" -> new KeyEvent(InputConstants.KEY_RETURN, InputConstants.KEYCODE_RETURN, 0, false);
                    case "escape" -> new KeyEvent(InputConstants.KEY_ESCAPE, 0, 0, false);
                    case "select_all" -> new KeyEvent(InputConstants.KEY_A, InputConstants.KEYCODE_A, InputConstants.MOD_CONTROL, false);
                    default -> {
                        if (!key.startsWith("key.keyboard.")) throw new IllegalArgumentException("Unsupported screen key");
                        var physical = InputConstants.getKey(key);
                        if (physical.equals(InputConstants.UNKNOWN))
                            throw new IllegalArgumentException("Expected a known keyboard key");
                        yield new KeyEvent(physical.getValue(), 0, 0, false);
                    }
                };
                ctx.runOnClient(mc -> {
                    var screen = mc.gui.screen();
                    if (screen == null) throw fail("ASSERTION", "No active screen");
                    screen.keyPressed(event);
                });
                yield readScreen(a);
            }
            case "type_text" -> {
                String text = Wire.string(a, "text");
                if (text.isEmpty() || text.length() > 128 || text.codePoints().anyMatch(Character::isISOControl))
                    throw new IllegalArgumentException("Invalid screen text");
                int count = ctx.computeOnClient(mc -> {
                    var screen = mc.gui.screen();
                    if (screen == null) throw fail("ASSERTION", "No active screen");
                    return (int) text.codePoints().filter(cp -> screen.charTyped(new CharacterEvent(cp))).count();
                });
                if (count != text.codePointCount(0, text.length())) throw fail("ASSERTION", "Screen declined text input");
                yield Wire.object("characters", count);
            }
            case "screen_click" -> {
                boolean handled = ctx.computeOnClient(mc -> {
                    Screen screen = mc.gui.screen();
                    if (screen == null) throw blocked("PREREQUISITE", "No open screen");
                    if (a.has("managed_recipe")) {
                        if (!FabricLoader.getInstance().isModLoaded("moddedmc-companion"))
                            throw blocked("PREREQUISITE", "The companion is not loaded");
                        if (!(screen instanceof AbstractContainerScreen<?> current) ||
                                !(current.getMenu() instanceof ChestMenu menu))
                            throw blocked("PREREQUISITE", "No open managed crafting menu");
                        var id = Identifier.tryParse(Wire.string(a, "managed_recipe"));
                        if (id == null) throw new IllegalArgumentException("Expected a recipe ID");
                        return ManagedRecipeProbe.select(menu, id);
                    }
                    if (a.has("jei_transfer")) {
                        if (!FabricLoader.getInstance().isModLoaded("jei")) throw blocked("PREREQUISITE", "JEI is not loaded");
                        JeiScreen.clickTransfer(mc, screen, Wire.string(a, "jei_transfer"));
                        return mc.gui.screen() != screen;
                    }
                    int x = screen.width / 2 + integer(a, "dx", -screen.width / 2, (screen.width - 1) / 2, 0);
                    int y = screen.height / 2 + integer(a, "dy", -screen.height / 2, (screen.height - 1) / 2, 0);
                    if (a.has("slot")) {
                        if (a.has("dx") || a.has("dy") || a.has("label"))
                            throw new IllegalArgumentException("Expected either a slot or screen coordinates/label");
                        if (!(screen instanceof AbstractContainerScreen<?> container))
                            throw fail("ASSERTION", "Expected a container screen");
                        var origin = (ContainerScreenAccess) container;
                        var target = slot(container, Wire.integer(a, "slot", 0, Integer.MAX_VALUE));
                        x = origin.testkitLeft() + target.x + 8;
                        y = origin.testkitTop() + target.y + 8;
                    }
                    if (a.has("label")) {
                        String label = Wire.string(a, "label");
                        var widgets = namedWidgets(screen, label).stream()
                            .filter(w -> clickableWidget(screen, w))
                            .toList();
                        if (widgets.size() != 1) throw fail("ASSERTION", "Expected one visible button labeled " + label);
                        var widget = widgets.getFirst();
                        if (a.has("above_slot")) {
                            if (!(screen instanceof AbstractContainerScreen<?> container))
                                throw fail("ASSERTION", "Expected a container screen");
                            var origin = (ContainerScreenAccess) container;
                            var slot = container.getMenu().getSlot(Wire.integer(a, "above_slot", 0, container.getMenu().slots.size() - 1));
                            if (widget.getX() != origin.testkitLeft() + slot.x
                                    || widget.getY() + widget.getHeight() > origin.testkitTop() + slot.y)
                                throw fail("ASSERTION", "Button " + label + " is not above slot " + slot.index);
                        }
                        x = widget.getX() + widget.getWidth() / 2;
                        y = widget.getY() + widget.getHeight() / 2;
                    }
                    // Harness buttons are logical left/right, independent of the SDL
                    // button codes used by Minecraft's screen events.
                    int button = integer(a, "button", 0, 1, 0) == 0
                        ? InputConstants.MOUSE_BUTTON_LEFT : InputConstants.MOUSE_BUTTON_RIGHT;
                    int modifiers = bool(a, "shift", false) ? InputConstants.MOD_SHIFT : 0;
                    if (bool(a, "control", false)) modifiers |= InputConstants.MOD_CONTROL;
                    var event = new MouseButtonEvent(x, y, new MouseButtonInfo(button, modifiers));
                    MouseButtonEvent release = event;
                    if (a.has("drag_to")) {
                        var to = a.getAsJsonArray("drag_to");
                        if (to == null || to.size() != 2)
                            throw new IllegalArgumentException("Expected drag endpoint [dx,dy]");
                        double tx = number(to.get(0)) + screen.width / 2;
                        double ty = number(to.get(1)) + screen.height / 2;
                        if (!(tx >= 0 && tx < screen.width && ty >= 0 && ty < screen.height))
                            throw new IllegalArgumentException("Drag endpoint outside screen");
                        release = new MouseButtonEvent(tx, ty, event.buttonInfo());
                    }
                    return clickScreen(mc, screen, event, release);
                });
                waitTicks(r, 1);
                yield Wire.object("handled", handled);
            }
            case "slot_click" -> slotClick(r);
            case "slot_drag" -> slotDrag(r);
            case "scroll" -> {
                double amount = number(a.get("amount"));
                int repeat = integer(a, "repeat", 1, 16, 1);
                if (a.has("screen_offset")) {
                    var offsets = a.getAsJsonArray("screen_offset");
                    if (a.has("slot") || offsets == null || offsets.size() != 2)
                        throw new IllegalArgumentException("Invalid screen offset");
                    double x = number(offsets.get(0)), y = number(offsets.get(1));
                    boolean consumed = ctx.computeOnClient(mc -> {
                        var screen = mc.gui.screen();
                        if (screen == null) return false;
                        for (int i = 0; i < repeat; i++)
                            if (!screen.mouseScrolled(screen.width / 2 + x, screen.height / 2 + y, 0, amount)) return false;
                        return true;
                    });
                    if (!consumed) throw fail("ASSERTION", "Screen declined scroll input");
                } else {
                    if (a.has("slot")) targetSlot(Wire.integer(a, "slot", 0, Integer.MAX_VALUE));
                    for (int i = 0; i < repeat; i++) ctx.getInput().scroll(amount);
                }
                waitTicks(r, 1); yield Wire.object("amount", amount);
            }
            case "screenshot" -> screenshot(r);
            case "assert_screenshot_pixels" -> assertScreenshotPixels(r);
            case "assert_model" -> model(a, false);
            case "assert_block_part" -> blockPart(a);
            case "assert_map_waypoint" -> {
                requireConnected();
                waitTicks(r, 1);
                String label = Wire.string(a, "label");
                String kind = "moddedmc:map_overlay/" + Wire.string(a, "kind");
                int x = integer(a, "x", -128, 127, 0);
                int z = integer(a, "z", -128, 127, 0);
                int minimum = integer(a, "minimum_painted", 0, 128 * 128, 1024);
                boolean present = bool(a, "present", true);
                yield ctx.computeOnClient(mc -> {
                    var id = mc.player.getMainHandItem().get(net.minecraft.core.component.DataComponents.MAP_ID);
                    var map = id == null ? null : mc.level.getMapData(id);
                    if (map == null) throw fail("ASSERTION", "held map data was not delivered");
                    int painted = 0;
                    for (byte color : map.colors) if (color != 0) painted++;
                    int matched = 0;
                    for (var marker : map.getDecorations()) {
                        var name = marker.name().orElse(null);
                        if (name != null && kind.equals(name.getStyle().getInsertion())
                                && label.equals(name.getString()) && marker.x() == x && marker.y() == z) {
                            matched++;
                        }
                    }
                    if (painted < minimum || matched != (present ? 1 : 0)) {
                        throw fail("ASSERTION", "map #" + id + ": painted=" + painted
                                + ", matching waypoints=" + matched + ", want=" + (present ? 1 : 0));
                    }
                    if (present) {
                        var rendered = new net.minecraft.client.renderer.state.MapRenderState();
                        mc.getMapRenderer().extractRenderState(id, map, rendered);
                        boolean fallback = rendered.decorations.stream().anyMatch(icon -> icon.name != null
                                && kind.equals(icon.name.getStyle().getInsertion()));
                        if (fallback) {
                            throw fail("ASSERTION", "waypoint used the vanilla fallback instead of its atlas sprite");
                        }
                    }
                    return Wire.object("painted", painted, "waypoints", matched);
                });
            }
            case "assert_break_stage" -> assertBreakStage(r);
            case "assert_item_displays" -> assertItemDisplays(a);
            case "assert_display_cycle" -> assertDisplayCycle(r);
            case "assert_world_text" -> assertWorldText(r);
            case "assert_item_display_interpolation" -> assertItemDisplayInterpolation(r);
            case "assert_fluid_boxes" -> assertFluidBoxes(a);
            case "assert_display_mesh" -> assertDisplayMesh(r);
            case "assert_placement_presentation" -> assertPlacementPresentation(r);
            case "assert_hud_text" -> {
                requireConnected();
                String pattern = Wire.string(a, "pattern");
                if (pattern.length() > 160) throw new IllegalArgumentException("HUD text pattern too long");
                var regex = java.util.regex.Pattern.compile(pattern);
                boolean present = bool(a, "present", true);
                Integer fromCenter = a.has("from_center") ? a.get("from_center").getAsInt() : null;
                Integer fromBottom = a.has("from_bottom") ? a.get("from_bottom").getAsInt() : null;
                waitTicks(r, 1);
                var submitted = ctx.computeOnClient(mc -> HudTextObservation.current());
                boolean visible = submitted.stream().anyMatch(line -> regex.matcher(line.text()).find()
                        && (fromCenter == null || line.fromCenter() == fromCenter)
                        && (fromBottom == null || line.fromBottom() == fromBottom));
                if (visible != present) {
                    throw fail("ASSERTION", "HUD text " + pattern + " wanted=" + present + "; drew " + submitted);
                }
                yield Wire.object("visible", visible);
            }
            case "set_hud_hidden" -> setHudHidden(r);
            case "assert_private_mesh" -> assertPrivateMesh(r);
            case "assert_world_mesh" -> assertWorldMesh(r);
            case "assert_timed_block_model" -> assertTimedBlockModel(r);
            case "assert_ponder_wires", "assert_ponder_parts" -> assertPonderFrame(r);
            case "assert_block_tooltip" -> assertBlockTooltip(r);
            case "assert_measurement" -> assertMeasurement(r);
            case "assert_item_tint" -> itemTint(a);
            case "assert_item_context" -> assertItemContext(a);
            case "assert_item_mesh" -> assertItemMesh(a);
            case "assert_held_model_animation" -> assertHeldModelAnimation(r);
            case "held_item_state" -> heldItemState(a);
            case "assert_renderer" -> assertRenderer(r);
            case "entity_presentation" -> entityPresentation(r);
            case "assert_entity_effect" -> assertEntityEffect(r);
            case "entity_bounds" -> entityBounds(r);
            case "assert_pick" -> assertPick(r);
            case "assert_render_state_changes" -> assertRenderStateChanges(r);
            case "assert_sound" -> assertEvent(r, r.args().has("stopped") && r.args().get("stopped").getAsBoolean()
                    ? "sound_stop" : "sound");
            case "set_subtitles" -> {
                boolean enabled = bool(a, "enabled", true);
                ctx.runOnClient(mc -> mc.options.showSubtitles().set(enabled));
                yield Wire.object("subtitles", enabled);
            }
            case "assert_subtitle" -> assertEvent(r, "subtitle");
            case "moving_audio" -> movingAudio(r);
            case "assert_particle" -> assertEvent(r, "particle");
            case "assert_no_render_errors" -> {
                long since = integer(a, "since_tick", 0, Integer.MAX_VALUE, 0);
                if (since > Observations.clientTick()) throw new IllegalArgumentException("Future observation tick");
                var errors = Observations.renderErrors(since);
                if (errors == null) throw blocked("PREREQUISITE", "Render diagnostic history unavailable");
                if (!errors.isEmpty()) throw fail("ASSERTION", "Render diagnostics: " +
                    errors.stream().limit(8).toList());
                yield Wire.object("errors", errors, "scope", "renderer/reload ERROR and missing/failed asset WARN", "since_tick", since);
            }
            case "frame_stats" -> frameStats(r);
            case "jvm_stats" -> {
                Runtime vm = Runtime.getRuntime();
                yield Wire.object("heap_used_bytes", vm.totalMemory()-vm.freeMemory(),
                    "heap_committed_bytes", vm.totalMemory(), "heap_max_bytes", vm.maxMemory());
            }
            case "log_tail" -> {
                int n = integer(a, "lines", 1, 1000, 100);
                Deque<String> tail = new ArrayDeque<>();
                try (var lines = Files.lines(runDir.resolve("game/logs/latest.log"))) {
                    lines.forEach(line -> {
                        if (tail.size() == n) tail.removeFirst();
                        tail.addLast(line.replace(System.getenv("MODDEDMC_TESTKIT_TOKEN"), "[redacted]"));
                    });
                }
                yield Wire.object("lines", tail);
            }
            case "shutdown" -> Wire.object("exiting", true);
            default -> throw blocked("UNSUPPORTED", "Unavailable command");
        };
    }
}
