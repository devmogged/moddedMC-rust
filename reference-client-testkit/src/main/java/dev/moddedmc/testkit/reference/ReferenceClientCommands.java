package dev.moddedmc.testkit.reference;

import com.google.gson.Gson;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonNull;
import com.mojang.blaze3d.platform.NativeImage;
import dev.moddedmc.testkit.ResourcePacks;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.List;
import java.util.UUID;
import java.util.concurrent.CompletableFuture;
import java.util.function.Supplier;
import net.minecraft.client.Camera;
import net.minecraft.client.CameraType;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Screenshot;
import net.minecraft.client.gui.screens.ChatScreen;
import net.minecraft.client.gui.screens.ConnectScreen;
import net.minecraft.client.gui.screens.DisconnectedScreen;
import net.minecraft.client.gui.screens.PauseScreen;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.client.multiplayer.ServerData;
import net.minecraft.client.multiplayer.resolver.ServerAddress;
import net.minecraft.commands.arguments.EntityAnchorArgument;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.inventory.ClickType;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.Vec3;
import org.lwjgl.glfw.GLFW;
import org.joml.Quaternionf;

/** Minecraft 1.21.1 operations. All game access happens on the client thread.
 * The protocol transport owns authentication, request framing and socket deadlines.
 */
final class ReferenceClientCommands {
    private static final List<String> COMMON = List.of("ping", "join", "disconnect", "reconnect", "wait_resource_pack",
            "wait_ticks", "wait_position", "look_at", "camera", "wait_chunks", "move", "jump", "sneak", "use", "attack",
            "hotbar_select", "key_press", "open_screen", "close_screen", "read_screen", "slot_click",
            "screenshot", "frame_stats", "jvm_stats", "shutdown");
    static final List<String> CAPABILITIES = ReferenceProfile.KINETICS == null ? COMMON
            : java.util.stream.Stream.concat(COMMON.stream(),
                    java.util.stream.Stream.of("assert_model", "assert_render_state_changes")).toList();
    private static final Gson GSON = new Gson();
    private final Minecraft client;
    private final Path runDir;
    private long ticks;
    private int lastPort;
    private Pending pending;
    private static final class TerrainWait {
        long lastTick = -1;
        int stable;
        JsonObject latest;
        boolean observe(Minecraft client, long tick) {
            if (lastTick == tick) return stable >= 3;
            lastTick = tick;
            latest = ReferenceCaptureState.terrain(client);
            stable = latest.get("ready").getAsBoolean() ? stable + 1 : 0;
            return stable >= 3;
        }
    }

    record Reply(String status, JsonObject result, String code, String message) {
        static Reply pass(JsonObject result) { return new Reply("PASS", result, null, null); }
        static Reply fail(String code, String message) { return new Reply("FAIL", new JsonObject(), code, message); }
        static Reply blocked(String code, String message) { return new Reply("BLOCKED", new JsonObject(), code, message); }
    }

    private static final class CommandFailure extends RuntimeException {
        final Reply reply;
        CommandFailure(Reply reply) { super(reply.message()); this.reply = reply; }
    }

    private record Pending(CompletableFuture<Reply> future, long deadline, boolean frame,
                           boolean assertion, Supplier<JsonObject> poll, Runnable cleanup,
                           Runnable abort) {}

    ReferenceClientCommands(Minecraft client, Path runDir) {
        this.client = client;
        this.runDir = runDir;
    }

    CompletableFuture<Reply> submit(String command, JsonObject args, long deadlineNanos) {
        CompletableFuture<Reply> future = new CompletableFuture<>();
        client.execute(() -> {
            if (future.isCancelled()) return;
            if (expired(deadlineNanos)) {
                future.complete(Reply.fail("TIMEOUT", "Deadline elapsed before client dispatch"));
                return;
            }
            if (pending != null) {
                future.complete(Reply.fail("INTERNAL", "Previous client command still pending"));
                return;
            }
            try {
                dispatch(command, args, deadlineNanos, future);
            } catch (CommandFailure failure) {
                future.complete(failure.reply);
            } catch (IllegalArgumentException failure) {
                future.complete(Reply.fail("BAD_REQUEST", failure.getMessage()));
            } catch (RuntimeException failure) {
                future.complete(Reply.fail("INTERNAL", failure.getClass().getSimpleName()));
            }
        });
        return future;
    }

    void onTick() { ticks++; advance(false); }
    void onFrame() {
        // A focus change invalidates the unattended run. Never drive desktop input.
        if (GLFW.glfwGetWindowAttrib(client.getWindow().getWindow(), GLFW.GLFW_FOCUSED) != 0) {
            if (pending != null) finish(Reply.blocked("PREREQUISITE", "Client acquired desktop focus"), true);
            client.stop();
            return;
        }
        advance(true);
    }

    private void advance(boolean frame) {
        if (pending == null) return;
        if (pending.future().isCancelled() || expired(pending.deadline())) {
            finish(Reply.fail(pending.assertion() ? "ASSERTION" : "TIMEOUT", "Client command deadline elapsed"), true);
            return;
        }
        if (frame != pending.frame()) return;
        try {
            JsonObject result = pending.poll().get();
            if (result != null) finish(Reply.pass(result), false);
        } catch (CommandFailure failure) {
            finish(failure.reply, true);
        } catch (RuntimeException failure) {
            finish(Reply.fail("INTERNAL", failure.getClass().getSimpleName()), true);
        }
    }

    private void finish(Reply reply, boolean aborted) {
        Pending old = pending;
        pending = null;
        try {
            old.cleanup().run();
            if (aborted) old.abort().run();
        } catch (RuntimeException failure) {
            old.future().complete(Reply.fail("INTERNAL", "Client command cleanup failed"));
            client.stop();
            return;
        }
        old.future().complete(reply);
    }

    private static boolean expired(long deadline) { return System.nanoTime() - deadline >= 0; }
    private static void noop() {}
    private void defer(CompletableFuture<Reply> future, long deadline, boolean frame, boolean assertion,
                       Supplier<JsonObject> poll) {
        pending = new Pending(future, deadline, frame, assertion, poll,
                ReferenceClientCommands::noop, ReferenceClientCommands::noop);
    }

    private void dispatch(String command, JsonObject a, long deadline, CompletableFuture<Reply> future) {
        switch (command) {
            case "ping" -> future.complete(Reply.pass(state()));
            case "join", "reconnect" -> {
                if (connected() || client.screen instanceof ConnectScreen) throw bad("Already connected or connecting");
                int port = command.equals("join") ? integer(a, "port", 1, 65535) : lastPort;
                if (command.equals("join") && !"127.0.0.1".equals(string(a, "host"))) {
                    throw bad("Reference client only joins 127.0.0.1");
                }
                if (port == 0) throw blocked("PREREQUISITE", "No previous successful join");
                String address = "127.0.0.1:" + port;
                ServerData server = new ServerData("Harness oracle", address, ServerData.Type.LAN);
                server.setResourcePackStatus(ServerData.ServerPackStatus.ENABLED);
                ConnectScreen.startConnecting(new TitleScreen(), client, new ServerAddress("127.0.0.1", port),
                        server, false, null);
                pending = new Pending(future, deadline, false, false, () -> {
                    if (client.screen instanceof DisconnectedScreen) throw failed("IO", "Reference join was disconnected");
                    if (!connected() || client.screen != null) return null;
                    lastPort = port;
                    return obj("username", client.player.getGameProfile().getName(),
                            "dimension", client.level.dimension().location().toString());
                }, ReferenceClientCommands::noop, this::cancelJoin);
            }
            case "disconnect" -> {
                cancelJoin();
                defer(future, deadline, false, false, () -> client.player == null && client.level == null
                        ? obj("connected", false) : null);
            }
            case "wait_resource_pack" -> {
                requirePlayer();
                JsonElement requiredArg = a.get("required");
                if (requiredArg != null && (!requiredArg.isJsonPrimitive() || !requiredArg.getAsJsonPrimitive().isBoolean()))
                    throw bad("Expected boolean required");
                boolean required = requiredArg == null || requiredArg.getAsBoolean();
                UUID expected = a.has("id") ? UUID.fromString(string(a, "id")) : null;
                defer(future, deadline, false, true, () -> {
                    requirePlayer();
                    try {
                        JsonObject result = ResourcePacks.observe(client, expected, required, false, client.getOverlay() == null);
                        return result.remove("satisfied").getAsBoolean() ? result : null;
                    } catch (ReflectiveOperationException failure) {
                        throw blocked("UNSUPPORTED", "Pinned pack-manager observation unavailable");
                    }
                });
            }
            case "wait_ticks" -> {
                int count = integer(a, "ticks", 0, 6000);
                long start = ticks;
                defer(future, deadline, false, false, () -> ticks - start >= count
                        ? obj("elapsed_ticks", ticks - start) : null);
            }
            case "wait_position" -> {
                requirePlayer();
                Vec3 target = vector(a, "pos");
                double tolerance = a.has("tolerance") ? number(a, "tolerance") : 0.1;
                if (tolerance < 0) throw bad("Negative position tolerance");
                defer(future, deadline, false, true, () -> {
                    requirePlayer();
                    return client.player.position().distanceTo(target) <= tolerance
                            ? obj("pos", xyz(client.player.position())) : null;
                });
            }
            case "look_at" -> {
                look(a);
                defer(future, deadline, true, false, this::view);
            }
            case "camera" -> {
                requirePlayer();
                Vec3 feet = vector(a, "pos");
                double yaw = number(a, "yaw"), pitch = number(a, "pitch");
                double tolerance = a.has("tolerance") ? number(a, "tolerance") : .01;
                if (Math.abs(pitch) > 90 || tolerance <= 0 || tolerance > .1) throw bad("Invalid camera arguments");
                client.options.setCameraType(CameraType.FIRST_PERSON);
                long[] last = {-1};
                int[] stable = {0};
                defer(future, deadline, true, true, () -> {
                    requirePlayer();
                    if (last[0] == ticks) return null;
                    last[0] = ticks;
                    if (client.player.position().distanceTo(feet) > tolerance || !client.player.isAlive()) {
                        stable[0] = 0;
                        return null;
                    }
                    client.player.setYRot((float)(yaw % 360));
                    client.player.setXRot((float)pitch);
                    Camera cam = client.gameRenderer.getMainCamera();
                    boolean matches = cam.isInitialized() && cam.getPosition().distanceTo(feet.add(0, client.player.getEyeHeight(), 0)) <= tolerance
                            && Math.abs(Math.IEEEremainder(cam.getYRot()-yaw,360)) < .05
                            && Math.abs(cam.getXRot()-pitch) < .05;
                    stable[0] = matches ? stable[0]+1 : 0;
                    return stable[0] >= 3 ? view() : null;
                });
            }
            case "wait_chunks" -> {
                requirePlayer();
                var terrain = new TerrainWait();
                defer(future, deadline, true, true, () -> {
                    requirePlayer();
                    return terrain.observe(client, ticks) ? terrain.latest : null;
                });
            }
            case "move", "jump", "sneak", "use", "attack", "key_press" -> hold(command, a, deadline, future);
            case "hotbar_select" -> {
                requirePlayer();
                int slot = integer(a, "slot", 0, 8);
                if (client.screen != null) throw blocked("PREREQUISITE", "Hotbar selection requires the in-world screen");
                KeyMapping key = client.options.keyHotbarSlots[slot];
                KeyMapping.click(key.getKey());
                defer(future, deadline, false, true, () -> client.player.getInventory().selected == slot
                        ? obj("slot", slot) : null);
            }
            case "open_screen" -> {
                requirePlayer();
                if (client.screen != null) throw bad("Close the current screen first");
                switch (string(a, "screen")) {
                    case "inventory" -> KeyMapping.click(client.options.keyInventory.getKey());
                    case "chat" -> client.setScreen(new ChatScreen(""));
                    case "pause" -> client.setScreen(new PauseScreen(true));
                    default -> throw bad("Unknown screen");
                }
                defer(future, deadline, false, false, () -> client.screen != null ? screen(a) : null);
            }
            case "close_screen" -> {
                if (client.screen != null) client.screen.onClose();
                defer(future, deadline, false, false, () -> client.screen == null ? screen(a) : null);
            }
            case "read_screen" -> future.complete(Reply.pass(screen(a)));
            case "slot_click" -> {
                requirePlayer();
                if (!(client.screen instanceof AbstractContainerScreen<?> menu)) {
                    throw blocked("PREREQUISITE", "No open container screen");
                }
                int slot = integer(a, "slot", 0, menu.getMenu().slots.size() - 1);
                int button = integer(a, "button", 0, 1);
                ClickType mode = switch (a.has("mode") ? string(a, "mode") : "pickup") {
                    case "pickup" -> ClickType.PICKUP;
                    case "quick_move" -> ClickType.QUICK_MOVE;
                    case "swap" -> ClickType.SWAP;
                    case "throw" -> ClickType.THROW;
                    default -> throw bad("Unknown click mode");
                };
                client.gameMode.handleInventoryMouseClick(menu.getMenu().containerId, slot, button, mode, client.player);
                long start = ticks;
                defer(future, deadline, false, false, () -> ticks > start ? screen(a) : null);
            }
            case "screenshot" -> {
                requirePlayer();
                String name = string(a, "name");
                if (!name.matches("[A-Za-z0-9_-]{1,80}")) throw bad("Invalid screenshot name");
                boolean hideHud = bool(a, "hide_hud", false);
                boolean waitChunks = bool(a, "wait_chunks", true);
                if (a.has("pos") || a.has("yaw") || a.has("pitch")) look(a);
                boolean oldHud = client.options.hideGui;
                long start = ticks;
                var terrain = new TerrainWait();
                client.options.hideGui = hideHud;
                pending = new Pending(future, deadline, true, true, () -> {
                    requirePlayer();
                    if (!client.player.isAlive()) throw failed("ASSERTION", "Cannot capture dead player");
                    if (ticks-start < 2 || (waitChunks && !terrain.observe(client, ticks))) return null;
                    JsonObject result = capture(name);
                    result.addProperty("hide_hud", hideHud);
                    result.add("terrain", waitChunks ? terrain.latest : obj("skipped", true));
                    return result;
                }, () -> client.options.hideGui = oldHud, ReferenceClientCommands::noop);
            }
            case "assert_model" -> {
                requirePlayer();
                BlockPos pos = blockPos(a);
                String expected = a.has("expected") ? string(a, "expected") : null;
                defer(future, deadline, true, true, () -> {
                    var sample = kineticSample(pos);
                    if (sample == null) return null;
                    if (expected != null && !expected.equals(sample.model())) {
                        throw failed("ASSERTION", "Expected " + expected + ", observed " + sample.model());
                    }
                    return obj("block", sample.block(), "model", sample.model(), "missing", false,
                            "renderer", sample.renderer(), "degrees_per_second", sample.degreesPerSecond(),
                            "render_seconds", sample.seconds(), "frame", sample.frame());
                });
            }
            case "assert_render_state_changes" -> {
                requirePlayer();
                BlockPos pos = blockPos(a);
                if (!"rotation".equals(string(a, "property"))) throw blocked("UNSUPPORTED", "Only kinetic rotation is observed");
                int duration = integer(a, "ticks", 1, 6000);
                long[] start = {-1};
                KineticSample[] first = {null}, changed = {null};
                defer(future, deadline, true, true, () -> {
                    var sample = kineticSample(pos);
                    if (sample == null) return null;
                    if (first[0] == null) { first[0] = sample; start[0] = ticks; return null; }
                    if (!first[0].model().equals(sample.model())) throw failed("ASSERTION", "Rendered model changed during rotation observation");
                    if (sample.frame() > first[0].frame() && Math.abs(first[0].rotation().dot(sample.rotation())) < .99999f) changed[0] = sample;
                    if (ticks - start[0] < duration) return null;
                    if (changed[0] == null) throw failed("ASSERTION", "No rotation change in rendered frames: speed "
                            + first[0].degreesPerSecond() + " -> " + sample.degreesPerSecond()
                            + " degrees/s, render seconds " + first[0].seconds() + " -> " + sample.seconds()
                            + ", frames " + first[0].frame() + " -> " + sample.frame());
                    return obj("before", quaternion(first[0].rotation()), "after", quaternion(changed[0].rotation()),
                            "observed_change", true, "model", sample.model(), "frame_before", first[0].frame(),
                            "frame_after", changed[0].frame());
                });
            }
            case "frame_stats" -> {
                int count = integer(a, "frames", 1, 10000);
                double[] intervals = new double[count];
                int[] index = {0};
                long[] last = {0};
                defer(future, deadline, true, false, () -> {
                    long now = System.nanoTime();
                    if (last[0] != 0) intervals[index[0]++] = (now - last[0]) / 1_000_000.0;
                    last[0] = now;
                    if (index[0] < count) return null;
                    Arrays.sort(intervals);
                    return obj("frames", count, "p50_ms", percentile(intervals, .50),
                            "p95_ms", percentile(intervals, .95), "p99_ms", percentile(intervals, .99),
                            "fps", count * 1000.0 / Arrays.stream(intervals).sum());
                });
            }
            case "jvm_stats" -> {
                Runtime runtime = Runtime.getRuntime();
                future.complete(Reply.pass(obj("heap_used_bytes", runtime.totalMemory() - runtime.freeMemory(),
                        "heap_committed_bytes", runtime.totalMemory(), "heap_max_bytes", runtime.maxMemory())));
            }
            case "shutdown" -> future.complete(Reply.pass(obj("exiting", true)));
            default -> future.complete(Reply.blocked("UNSUPPORTED", "Reference command not implemented"));
        }
    }

    private KineticSample kineticSample(BlockPos pos) {
        requirePlayer();
        if (ReferenceProfile.KINETICS == null) throw blocked("UNSUPPORTED", "This release has no kinetic probe");
        try { return ReferenceProfile.KINETICS.apply(client, pos); }
        catch (IllegalStateException failure) { throw failed("ASSERTION", failure.getMessage()); }
    }

    private static BlockPos blockPos(JsonObject a) {
        Vec3 p = vector(a, "pos");
        if (p.x != Math.rint(p.x) || p.y != Math.rint(p.y) || p.z != Math.rint(p.z)
                || Math.abs(p.x) > 30000000 || Math.abs(p.z) > 30000000 || Math.abs(p.y) > 2048) throw bad("Expected integer block position");
        return new BlockPos((int) p.x, (int) p.y, (int) p.z);
    }

    private static float[] quaternion(Quaternionf q) { return new float[]{q.x, q.y, q.z, q.w}; }

    private void hold(String command, JsonObject a, long deadline, CompletableFuture<Reply> future) {
        requirePlayer();
        if (client.screen != null) throw blocked("PREREQUISITE", "Input requires the in-world screen");
        int count = a.has("ticks") ? integer(a, "ticks", 1, 6000) : 1;
        boolean sneaking = bool(a, "sneaking", false);
        if (sneaking && (!(command.equals("use") || command.equals("attack"))
                || a.has("phase") && !string(a, "phase").equals("tap"))) {
            throw bad("Sneaking requires a use or attack tap");
        }
        KeyMapping key = switch (command) {
            case "move" -> switch (string(a, "direction")) {
                case "forward" -> client.options.keyUp;
                case "back" -> client.options.keyDown;
                case "left" -> client.options.keyLeft;
                case "right" -> client.options.keyRight;
                default -> throw bad("Unknown movement direction");
            };
            case "jump" -> client.options.keyJump;
            case "sneak" -> client.options.keyShift;
            case "use" -> client.options.keyUse;
            case "attack" -> client.options.keyAttack;
            default -> Arrays.stream(client.options.keyMappings)
                    .filter(mapping -> mapping.getName().equals(string(a, "mapping")))
                    .findFirst().orElseThrow(() -> blocked("UNSUPPORTED", "Unknown key mapping"));
        };
        long start = ticks;
        KeyMapping sneak = client.options.keyShift;
        if (sneaking && (sneak.isDown() || key.getKey().equals(sneak.getKey()))) {
            throw bad("Sneak mapping already held or shared with the action");
        }
        if (sneaking) press(sneak);
        else press(key);
        int lead = sneaking ? 2 : 0;
        pending = new Pending(future, deadline, false, false,
                () -> {
                    long elapsed = ticks - start;
                    if (sneaking && elapsed == lead) {
                        requirePlayer();
                        if (!client.player.isShiftKeyDown()) throw failed("ASSERTION", "Player did not start sneaking");
                        press(key);
                    }
                    return elapsed >= count + lead ? obj("ticks", elapsed - lead,
                            "mapping", key.getName(), "pos", connected() ? xyz(client.player.position()) : null) : null;
                },
                () -> {
                    if (!sneaking || ticks - start >= lead) release(key);
                    if (sneaking) release(sneak);
                },
                ReferenceClientCommands::noop);
    }

    private static void press(KeyMapping key) {
        key.setDown(true);
        KeyMapping.click(key.getKey());
    }

    private static void release(KeyMapping key) {
        key.setDown(false);
        while (key.consumeClick()) { /* discard unconsumed synthetic click */ }
    }

    private void cancelJoin() {
        if (client.screen instanceof ConnectScreen connecting) connecting.onClose();
        if (client.level != null || client.getConnection() != null) client.disconnect(new TitleScreen());
    }

    private boolean connected() {
        return client.player != null && client.level != null && client.getConnection() != null
                && client.getConnection().isAcceptingMessages();
    }

    private void requirePlayer() {
        if (!connected()) throw blocked("NOT_CONNECTED", "Reference player not connected");
    }

    private JsonObject state() {
        return obj("connected", connected(), "client_tick", ticks, "username", client.getUser().getName(),
                "dimension", connected() ? client.level.dimension().location().toString() : null);
    }

    private void look(JsonObject a) {
        requirePlayer();
        if (a.has("pos") && !a.has("yaw") && !a.has("pitch")) {
            client.player.lookAt(EntityAnchorArgument.Anchor.EYES, vector(a, "pos"));
        } else if (!a.has("pos") && a.has("yaw") && a.has("pitch")) {
            double yaw = number(a, "yaw"), pitch = number(a, "pitch");
            if (Math.abs(yaw) > 360 || Math.abs(pitch) > 90) throw bad("Invalid camera angles");
            client.player.setYRot((float) yaw);
            client.player.setXRot((float) pitch);
        } else throw bad("Provide either pos or yaw and pitch");
    }

    private JsonObject view() {
        requirePlayer();
        Camera camera = client.gameRenderer.getMainCamera();
        return obj("pos", xyz(camera.getPosition()), "yaw", camera.getYRot(), "pitch", camera.getXRot());
    }

    private JsonObject capture(String name) {
        Path directory = runDir.resolve("screenshots");
        Path destination = directory.resolve(name + ".png");
        Path temp = null;
        try {
            Files.createDirectories(directory);
            if (!directory.toRealPath().equals(directory) || Files.exists(destination, java.nio.file.LinkOption.NOFOLLOW_LINKS))
                throw new IOException("Unsafe or existing screenshot path");
            temp = Files.createTempFile(directory, ".frame-", ".png");
            try (NativeImage image = Screenshot.takeScreenshot(client.getMainRenderTarget())) {
                image.writeToFile(temp);
                Files.move(temp, destination);
                var buffered = javax.imageio.ImageIO.read(destination.toFile());
                if (buffered == null || buffered.getWidth() != 1280 || buffered.getHeight() != 720)
                    throw failed("ASSERTION", "Invalid screenshot dimensions or PNG");
                long count=0, bright=0;
                double[] sum=new double[3], squares=new double[3];
                for(int y=108;y<612;y+=2) for(int x=128;x<1152;x+=2) {
                    int pixel=buffered.getRGB(x,y), r=pixel>>16&255, g=pixel>>8&255, b=pixel&255;
                    sum[0]+=r;sum[1]+=g;sum[2]+=b; squares[0]+=r*r;squares[1]+=g*g;squares[2]+=b*b;
                    if(Math.max(r,Math.max(g,b))>=24) bright++;
                    count++;
                }
                double variance=0;
                for(int i=0;i<3;i++) variance+=Math.max(0,squares[i]/count-Math.pow(sum[i]/count,2));
                double deviation=Math.sqrt(variance/3), brightFraction=(double)bright/count;
                if(deviation<2 || brightFraction<.01) throw failed("ASSERTION", "Blank framebuffer: retained " + name + ".png");
                return obj("path", "screenshots/" + name + ".png", "width", image.getWidth(),
                        "height", image.getHeight(), "camera", connected() ? view() : null,
                        "pixel_deviation", deviation, "bright_fraction", brightFraction);
            }
        } catch (IOException failure) {
            throw failed("IO", "Could not save screenshot");
        } finally {
            if (temp != null) try { Files.deleteIfExists(temp); } catch (IOException ignored) { }
        }
    }

    private JsonObject screen(JsonObject a) {
        Screen active = client.screen;
        JsonObject result = obj("class", active == null ? null : active.getClass().getName(),
                "title", active == null ? null : active.getTitle().getString(), "container_id", null,
                "slots", null, "cursor", null);
        if (active instanceof AbstractContainerScreen<?> container) {
            JsonArray slots = new JsonArray();
            int tooltipSlot = a.has("tooltip_slot") ? integer(a, "tooltip_slot", 0, container.getMenu().slots.size() - 1) : -1;
            for (Slot slot : container.getMenu().slots) {
                JsonObject data = stack(slot.getItem());
                data.addProperty("index", slot.index);
                data.add("tooltip", slot.index == tooltipSlot
                        ? GSON.toJsonTree(Screen.getTooltipFromItem(client, slot.getItem()).stream().map(c -> c.getString()).toList())
                        : JsonNull.INSTANCE);
                slots.add(data);
            }
            result.addProperty("container_id", container.getMenu().containerId);
            result.add("slots", slots);
            result.add("cursor", stack(container.getMenu().getCarried()));
        }
        return result;
    }

    private static JsonObject stack(ItemStack stack) {
        return obj("item", stack.isEmpty() ? "minecraft:air" : BuiltInRegistries.ITEM.getKey(stack.getItem()).toString(),
                "count", stack.getCount());
    }
    private static double percentile(double[] sorted, double q) { return sorted[(int) Math.ceil(q * sorted.length) - 1]; }
    private static double[] xyz(Vec3 v) { return new double[]{v.x, v.y, v.z}; }
    static JsonObject obj(Object... pairs) {
        JsonObject o = new JsonObject();
        for (int i = 0; i < pairs.length; i += 2) o.add((String) pairs[i], GSON.toJsonTree(pairs[i + 1]));
        return o;
    }
    private static String string(JsonObject a, String key) {
        JsonElement v = a.get(key);
        if (v == null || !v.isJsonPrimitive() || !v.getAsJsonPrimitive().isString()) throw bad("Expected string " + key);
        return v.getAsString();
    }
    private static boolean bool(JsonObject a, String key, boolean fallback) {
        if (!a.has(key)) return fallback;
        JsonElement value = a.get(key);
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isBoolean()) throw bad("Expected boolean " + key);
        return value.getAsBoolean();
    }
    private static double number(JsonObject a, String key) { return number(a.get(key), key); }
    private static double number(JsonElement v, String key) {
        if (v == null || !v.isJsonPrimitive() || !v.getAsJsonPrimitive().isNumber()) throw bad("Expected number " + key);
        double d = v.getAsDouble();
        if (!Double.isFinite(d)) throw bad("Non-finite " + key);
        return d;
    }
    private static int integer(JsonObject a, String key, int min, int max) {
        double n = number(a, key);
        if (n < min || n > max || n != Math.rint(n)) throw bad("Invalid integer " + key);
        return (int) n;
    }
    private static Vec3 vector(JsonObject a, String key) {
        JsonElement v = a.get(key);
        if (v == null || !v.isJsonArray() || v.getAsJsonArray().size() != 3) throw bad("Expected xyz " + key);
        JsonArray values = v.getAsJsonArray();
        return new Vec3(number(values.get(0), key), number(values.get(1), key), number(values.get(2), key));
    }
    private static CommandFailure bad(String message) { return failed("BAD_REQUEST", message); }
    private static CommandFailure failed(String code, String message) { return new CommandFailure(Reply.fail(code, message)); }
    private static CommandFailure blocked(String code, String message) { return new CommandFailure(Reply.blocked(code, message)); }
}
