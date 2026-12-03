package dev.moddedmc.testkit;

import com.google.gson.*;
import net.fabricmc.fabric.api.client.gametest.v1.FabricClientGameTest;
import net.fabricmc.fabric.api.client.gametest.v1.context.ClientGameTestContext;
import net.fabricmc.fabric.api.client.gametest.v1.screenshot.TestScreenshotOptions;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.*;
import net.minecraft.client.gui.screens.*;
import net.minecraft.client.gui.screens.inventory.*;
import net.minecraft.client.multiplayer.*;
import net.minecraft.client.multiplayer.resolver.ServerAddress;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.Vec3;
import java.io.IOException;
import java.nio.file.*;
import java.util.*;

/** One long-lived Fabric gametest; its own thread drives only Fabric's in-client input. */
public final class Testkit implements FabricClientGameTest {
    private static final List<String> CAPABILITIES = List.of("hello", "ping", "join",
        "disconnect", "reconnect", "wait_ticks", "wait_position", "look_at", "move",
        "jump", "sneak", "use", "attack", "hotbar_select", "key_press", "open_screen",
        "close_screen", "read_screen", "scroll", "screenshot", "assert_model",
        "jvm_stats", "log_tail", "shutdown");
    private ClientGameTestContext ctx;
    private Path runDir;
    private long ticks;
    private int lastPort;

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
            });
            try (Transport transport = new Transport(port, token, "26.3", "fabric", CAPABILITIES)) {
                transport.start(runDir, ctx.computeOnClient(mc -> mc.getUser().getName()));
                while (!transport.isClosed()) {
                    Wire.Request request = transport.poll();
                    if (request == null) { tick(); continue; }
                    try {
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
    private void check(Wire.Request request) {
        if (System.nanoTime() >= request.deadline()) throw fail("TIMEOUT", "Deadline elapsed");
    }
    private void tick() { ctx.waitTick(); ticks++; }
    private void waitTicks(Wire.Request r, int count) {
        for (int i = 0; i < count; i++) { check(r); tick(); }
    }
    private boolean connected() { return ctx.computeOnClient(mc -> mc.level != null && mc.player != null && mc.getConnection() != null); }
    private void requireConnected() { if (!connected()) throw blocked("NOT_CONNECTED", "No play connection"); }
    private JsonObject state() {
        return ctx.computeOnClient(mc -> Wire.object("connected", mc.level != null && mc.player != null,
            "client_tick", ticks, "username", mc.getUser().getName(),
            "dimension", mc.level == null ? null : mc.level.dimension().identifier().toString()));
    }
    private void disconnect() {
        ctx.runOnClient(mc -> {
            if (mc.level != null || mc.getConnection() != null) mc.disconnect(new TitleScreen(), false);
            else mc.gui.setScreen(new TitleScreen());
        });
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
        return ctx.computeOnClient(mc -> {
            if (mc.player == null) return new JsonObject();
            var camera = mc.gameRenderer.mainCamera();
            Vec3 pos = camera.position();
            return Wire.object("pos", List.of(pos.x, pos.y, pos.z),
                "yaw", camera.yRot(), "pitch", camera.xRot());
        });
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
    private void hold(Wire.Request r, KeyMapping key, int duration) {
        ctx.getInput().holdKey(key);
        try { waitTicks(r, duration); }
        finally { ctx.getInput().releaseKey(key); }
    }
    private static JsonObject stack(ItemStack s) {
        return Wire.object("item", BuiltInRegistries.ITEM.getKey(s.getItem()).toString(), "count", s.getCount());
    }
    private JsonObject readScreen(JsonObject a) {
        return ctx.computeOnClient(mc -> {
            Screen screen = mc.gui.screen();
            JsonObject info = Wire.object("class", screen == null ? null : screen.getClass().getName(),
                "title", screen == null ? null : screen.getTitle().getString(),
                "container_id", null, "slots", null, "cursor", null);
            if (screen instanceof AbstractContainerScreen<?> container) {
                var menu = container.getMenu();
                JsonArray slots = new JsonArray();
                int tooltipSlot = integer(a, "tooltip_slot", 0, Math.max(0, menu.slots.size() - 1), -1);
                for (var slot : menu.slots) {
                    JsonObject item = stack(slot.getItem());
                    item.addProperty("index", slot.index);
                    item.add("tooltip", Wire.GSON.toJsonTree(tooltipSlot == slot.index
                        ? Screen.getTooltipFromItem(mc, slot.getItem()).stream().map(c -> c.getString()).toList() : null));
                    slots.add(item);
                }
                info.addProperty("container_id", menu.containerId);
                info.add("slots", slots);
                info.add("cursor", stack(menu.getCarried()));
            }
            return info;
        });
    }
    private JsonObject screenshot(Wire.Request r) throws IOException {
        JsonObject a = r.args();
        String name = Wire.string(a, "name");
        if (!name.matches("[A-Za-z0-9_-]{1,80}")) throw new IllegalArgumentException("Invalid screenshot name");
        Path dir = runDir.resolve("screenshots");
        Files.createDirectories(dir);
        if (!dir.toRealPath().equals(dir) || Files.exists(dir.resolve(name + ".png"), LinkOption.NOFOLLOW_LINKS))
            throw new IllegalArgumentException("Unsafe or existing screenshot path");
        if (a.has("pos") || a.has("yaw")) { look(a); waitTicks(r, 2); }
        check(r);
        Path path = ctx.takeScreenshot(TestScreenshotOptions.of(name).disableCounterPrefix()
            .withSize(1280, 720).withDestinationDir(dir));
        return Wire.object("path", runDir.relativize(path.toAbsolutePath()).toString().replace('\\','/'),
            "width", 1280, "height", 720, "camera", camera());
    }
    private JsonObject model(JsonObject a) {
        requireConnected();
        Vec3 v = position(a);
        if (v.x != Math.floor(v.x) || v.y != Math.floor(v.y) || v.z != Math.floor(v.z))
            throw new IllegalArgumentException("Block coordinates must be integers");
        BlockPos pos = BlockPos.containing(v);
        return ctx.computeOnClient(mc -> {
            if (!mc.level.hasChunkAt(pos)) throw blocked("PREREQUISITE", "Chunk not loaded");
            var state = mc.level.getBlockState(pos);
            var set = mc.getModelManager().getBlockStateModelSet();
            var model = set.get(state);
            String block = BuiltInRegistries.BLOCK.getKey(state.getBlock()).toString();
            String particle = model.particleMaterial().sprite().contents().name().toString();
            if (state.isAir() || model == set.missingModel() || particle.equals("minecraft:missingno"))
                throw fail("ASSERTION", "Missing/empty block model at position: " + block);
            if (a.has("expected")) throw blocked("UNSUPPORTED", "Exact baked model identity is not exposed by this adapter yet");
            return Wire.object("block", block, "particle_sprite", particle, "missing", false);
        });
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
            case "wait_ticks" -> {
                int n = Wire.integer(a, "ticks", 0, 100000); waitTicks(r, n);
                yield Wire.object("elapsed_ticks", n);
            }
            case "wait_position" -> {
                requireConnected();
                Vec3 target = position(a);
                double tolerance = a.has("tolerance") ? number(a.get("tolerance")) : 0.1;
                if (tolerance < 0) throw new IllegalArgumentException("Invalid tolerance");
                while (!ctx.computeOnClient(mc -> mc.player != null && mc.player.position().distanceTo(target) <= tolerance)) {
                    if (System.nanoTime() >= r.deadline()) throw fail("ASSERTION", "Position did not match");
                    tick();
                }
                yield playerPosition();
            }
            case "look_at" -> { look(a); waitTicks(r, 1); yield camera(); }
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
                    default -> Arrays.stream(mc.options.keyMappings).filter(k -> k.getName().equals(Wire.string(a, "mapping")))
                        .findFirst().orElseThrow(() -> new IllegalArgumentException("Unknown mapping"));
                });
                int duration = integer(a, "ticks", 1, 100000, 1);
                hold(r, key, duration);
                JsonObject result = playerPosition();
                result.addProperty("ticks", duration);
                result.addProperty("mapping", key.getName());
                yield result;
            }
            case "hotbar_select" -> {
                requireConnected();
                int slot = Wire.integer(a, "slot", 0, 8);
                hold(r, ctx.computeOnClient(mc -> mc.options.keyHotbarSlots[slot]), 1);
                int selected = ctx.computeOnClient(mc -> mc.player.getInventory().getSelectedSlot());
                if (selected != slot) throw fail("ASSERTION", "Hotbar selection did not change");
                yield Wire.object("slot", selected);
            }
            case "open_screen" -> {
                requireConnected();
                ctx.runOnClient(mc -> mc.gui.setScreen(switch (Wire.string(a, "screen")) {
                    case "inventory" -> new InventoryScreen(mc.player);
                    case "chat" -> new ChatScreen("", false);
                    case "pause" -> new PauseScreen(true);
                    default -> throw new IllegalArgumentException("Unsupported screen");
                }));
                yield readScreen(a);
            }
            case "close_screen" -> {
                ctx.runOnClient(mc -> { if (mc.gui.screen() != null) mc.gui.screen().onClose(); });
                yield readScreen(a);
            }
            case "read_screen" -> readScreen(a);
            case "scroll" -> {
                if (a.has("slot")) throw blocked("UNSUPPORTED", "Slot-targeted scroll not implemented");
                double amount = number(a.get("amount")); ctx.getInput().scroll(amount);
                waitTicks(r, 1); yield Wire.object("amount", amount);
            }
            case "screenshot" -> screenshot(r);
            case "assert_model" -> model(a);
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
