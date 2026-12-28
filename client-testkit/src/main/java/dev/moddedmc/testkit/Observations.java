package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import java.util.*;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.resources.Identifier;
import org.lwjgl.sdl.SDLProperties;
import org.lwjgl.sdl.SDLVideo;
import org.lwjgl.system.JNI;
import org.lwjgl.system.MemoryStack;
import org.lwjgl.system.MemoryUtil;
import org.lwjgl.system.Platform;
import org.lwjgl.system.linux.X11;

/** Bounded test-only observations. Hooks record client effects, not network packets. */
public final class Observations {
    public record MenuLabel(String text, int x, int y, int color) {}
    public interface MenuText {
        List<MenuLabel> testkitLabels();
        String testkitSlotHint();
    }

    public interface CustomParticle {
        Identifier moddedmc$effectId();
        default net.minecraft.world.entity.Entity moddedmc$target() { return null; }
    }

    private Observations() {}
    public static final boolean ENABLED = System.getenv("MODDEDMC_TESTKIT_TOKEN") != null
        && System.getenv("MODDEDMC_TESTKIT_RUN_DIR") != null;
    private static long tick;
    private static LandingObservation landing;
    private static ClientLevel landingLevel;
    private static LocalPlayer landingPlayer;
    private static PlayerTeleportObservation playerTeleport;
    private static ClientLevel teleportLevel;
    private static LocalPlayer teleportPlayer;
    private static Object teleportConnection;

    static synchronized JsonObject armPlayerTeleport(Minecraft client, Boolean expectedRiding) {
        if (!ENABLED || client.level == null || client.player == null || client.getConnection() == null)
            throw new IllegalStateException("Teleport observation requires a connected test client");
        if (playerTeleport != null) throw new IllegalStateException("Teleport observation already armed");
        boolean riding = client.player.isPassenger();
        if (expectedRiding != null && riding != expectedRiding)
            throw new IllegalStateException("Local player riding preimage changed before teleport arm");
        playerTeleport = new PlayerTeleportObservation(tick);
        teleportLevel = client.level;
        teleportPlayer = client.player;
        teleportConnection = client.getConnection();
        return Wire.object("armed", true, "armed_tick", tick, "riding", riding,
                "player_uuid", client.player.getUUID().toString());
    }

    private static boolean sameTeleportClient(Minecraft client) {
        return client.level == teleportLevel && client.player == teleportPlayer
                && client.getConnection() == teleportConnection;
    }

    /** Called only after the actual client player-position handler has applied the received move. */
    public static synchronized void playerTeleportApplied(Minecraft client) {
        if (!ENABLED || playerTeleport == null) return;
        if (!sameTeleportClient(client)) {
            playerTeleport.invalidate("Client player, level or connection changed");
            return;
        }
        var player = client.player;
        playerTeleport.receive(new PlayerTeleportObservation.Sample(tick, player.getX(), player.getY(),
                player.getZ(), player.isPassenger(), player.getUUID().toString()));
    }

    static synchronized PlayerTeleportObservation.Snapshot playerTeleportSnapshot(Minecraft client) {
        if (playerTeleport == null) return null;
        if (!sameTeleportClient(client)) playerTeleport.invalidate("Client player, level or connection changed");
        else playerTeleport.expire(tick);
        return playerTeleport.snapshot();
    }

    static synchronized void clearPlayerTeleport() {
        playerTeleport = null;
        teleportLevel = null;
        teleportPlayer = null;
        teleportConnection = null;
    }

    static synchronized void armLanding(Minecraft client, LandingObservation next) {
        if (!ENABLED || client.level == null || client.player == null || client.getConnection() == null)
            throw new IllegalStateException("Landing observation requires a connected test client");
        if (landing != null) throw new IllegalStateException("Landing observation already armed");
        landing = next;
        landingLevel = client.level;
        landingPlayer = client.player;
    }

    static synchronized LandingObservation.Snapshot landingSnapshot() {
        return landing == null ? null : landing.snapshot();
    }

    static synchronized LandingObservation.Snapshot finishedLanding() {
        return landing != null && landing.done() ? landing.snapshot() : null;
    }

    static synchronized void clearLanding() {
        landing = null;
        landingLevel = null;
        landingPlayer = null;
    }
    private record AmbientSample(long tick, int count) {}
    private static final Map<net.minecraft.world.entity.Entity, AmbientSample> ambient = new IdentityHashMap<>();
    private static boolean sawWindow, unsafeFocus;
    private static final boolean USE_X11_CHECK = ENABLED && Platform.get() == Platform.LINUX;
    private static long lastNativeWindow, x11Frames;
    private static final int HISTORY_TICKS = 6000;
    private record EventKey(String kind, String id) {}
    private static final NavigableMap<Long, Map<EventKey, Long>> events = new TreeMap<>();
    private static final Deque<Event> renderErrors = new ArrayDeque<>();
    private static long renderErrorsDroppedThrough = -1;
    private static boolean renderLogInstalled;
    // Identity matters: geometrically equal models can have different resource IDs.
    private static final Map<Object, Set<String>> bakedModels = new IdentityHashMap<>();
    private record Event(String kind, String id, long tick) {}
    private static long frameStart;
    private static long[] intervals;
    private static int frameCount;

    public static synchronized void tick(Minecraft client) {
        if (!ENABLED) return;
        tick++;
        if (playerTeleport != null) {
            if (!sameTeleportClient(client)) playerTeleport.invalidate("Client player, level or connection changed");
            else playerTeleport.expire(tick);
        }
        if (landing != null && !landing.done()) {
            var player = client.player;
            if (client.level != landingLevel || player != landingPlayer || client.getConnection() == null) {
                landing.abort("Client player or level changed");
            } else {
                landing.sample(new LandingObservation.Sample(tick, player.getX(), player.getY(), player.getZ(),
                        player.getDeltaMovement().y, player.onGround(), client.options.keyShift.isDown(),
                        player.isShiftKeyDown(), player.isCrouching()));
            }
            if (landing.done()) {
                landingLevel = null;
                landingPlayer = null;
            }
        }
        ambient.entrySet().removeIf(entry -> entry.getValue().tick() < tick - 1 || entry.getKey().isRemoved());
        events.headMap(tick - HISTORY_TICKS, false).clear();
    }
    public static synchronized long clientTick() { return tick; }

    public static synchronized void window(long handle) {
        if (!ENABLED) return;
        long flags = SDLVideo.SDL_GetWindowFlags(handle);
        sawWindow = true;
        if ((flags & SDLVideo.SDL_WINDOW_INPUT_FOCUS) != 0 ||
                (flags & SDLVideo.SDL_WINDOW_NOT_FOCUSABLE) == 0) unsafeFocus = true;
        // Keep the sticky SDL check every frame. Also sample actual keyboard
        // focus on creation and periodically without an X11 round trip per frame.
        if (USE_X11_CHECK && !unsafeFocus && (lastNativeWindow != handle || (++x11Frames & 15) == 0)) {
            lastNativeWindow = handle;
            if (!LinuxWindowFocus.safe(handle)) unsafeFocus = true;
        }
    }
    public static synchronized boolean safeWindow() { return sawWindow && !unsafeFocus; }

    private static final class LinuxWindowFocus {
        private static final long QUERY = load();

        private static long load() {
            try { return X11.getLibrary().getFunctionAddress("XGetInputFocus"); }
            catch (LinkageError unavailable) { return 0; }
        }

        static boolean safe(long handle) {
            if (QUERY == 0 || !"1".equals(System.getenv("MODDEDMC_TESTKIT_OWNED_XVFB")) ||
                    !"x11".equals(SDLVideo.SDL_GetCurrentVideoDriver())) return false;
            int props = SDLVideo.SDL_GetWindowProperties(handle);
            long display = SDLProperties.SDL_GetPointerProperty(
                    props, SDLVideo.SDL_PROP_WINDOW_X11_DISPLAY_POINTER, 0);
            long window = SDLProperties.SDL_GetNumberProperty(
                    props, SDLVideo.SDL_PROP_WINDOW_X11_WINDOW_NUMBER, 0);
            if (display == 0 || window <= 1) return false;
            try (MemoryStack stack = MemoryStack.stackPush()) {
                var focused = stack.callocPointer(1);
                var revert = stack.callocInt(1);
                // Read the X server that owns this exact SDL window.
                if (JNI.invokePPPI(display, MemoryUtil.memAddress(focused),
                        MemoryUtil.memAddress(revert), QUERY) == 0) return false;
                long target = focused.get(0);
                // PointerRoot can focus whichever window contains the pointer.
                return target != 1 && target != window;
            }
        }
    }

    public static synchronized void frame(long handle) {
        if (!ENABLED) return;
        window(handle);
        if (intervals == null || frameCount == intervals.length) return;
        long now = System.nanoTime();
        if (frameStart != 0) intervals[frameCount++] = now - frameStart;
        frameStart = now;
    }
    static synchronized void startFrames(int frames) {
        intervals = new long[frames];
        frameCount = 0;
        frameStart = 0;
    }
    static synchronized JsonObject frameStats() {
        if (intervals == null || frameCount != intervals.length) return null;
        long[] sorted = intervals.clone();
        Arrays.sort(sorted);
        long total = Arrays.stream(sorted).sum();
        return Wire.object("frames", sorted.length, "p50_ms", percentile(sorted, 50),
            "p95_ms", percentile(sorted, 95), "p99_ms", percentile(sorted, 99),
            "fps", sorted.length * 1e9 / total);
    }
    static synchronized void stopFrames() { intervals = null; frameStart = 0; }
    private static double percentile(long[] sorted, int percentile) {
        return sorted[(int)Math.ceil(sorted.length * percentile / 100.0) - 1] / 1e6;
    }

    public static synchronized void ambientParticle(net.minecraft.world.entity.Entity entity) {
        if (!ENABLED || entity == null || entity.isRemoved()) return;
        var prior = ambient.get(entity);
        ambient.put(entity, new AmbientSample(tick, prior != null && prior.tick() == tick ? prior.count() + 1 : 1));
    }

    static synchronized int ambientParticleCount(net.minecraft.world.entity.Entity entity) {
        var sample = ambient.get(entity);
        return entity.isRemoved() || sample == null || sample.tick() != tick ? 0 : sample.count();
    }

    public static synchronized void event(String kind, String id) {
        if (!ENABLED) return;
        events.computeIfAbsent(tick, ignored -> new HashMap<>())
            .merge(new EventKey(kind, id), 1L, Long::sum);
    }
    public static void itemParticle(String item, String model, int count, String name, String sprite) {
        event("item_particle", itemParticleKey(item, model, count, name, sprite));
    }
    static String itemParticleKey(String item, String model, int count, String name, String sprite) {
        return Wire.object("item", item, "model", model, "count", count, "name", name, "sprite", sprite).toString();
    }
    static synchronized JsonObject eventStats(String kind, String id, long since) {
        if (since < tick - HISTORY_TICKS) return null;
        long count = 0, last = -1;
        var key = new EventKey(kind, id);
        for (var entry : events.tailMap(since, true).entrySet()) {
            long n = entry.getValue().getOrDefault(key, 0L);
            if (n != 0) { count += n; last = entry.getKey(); }
        }
        return Wire.object("count", count, "tick", last < 0 ? null : last);
    }
    static synchronized List<String> observedIds(String kind, long since) {
        return events.tailMap(since, true).values().stream()
            .flatMap(entries -> entries.keySet().stream())
            .filter(key -> key.kind().equals(kind))
            .map(EventKey::id).distinct().sorted().limit(8)
            .map(id -> id.substring(0, Math.min(id.length(), 512))).toList();
    }
    public static synchronized void baked(Object part, String id) {
        bakedModels.computeIfAbsent(part, ignored -> new TreeSet<>()).add(id);
    }
    public static synchronized void clearBakedModels() { bakedModels.clear(); }
    static synchronized Set<String> modelIds(Object part) {
        return Set.copyOf(bakedModels.getOrDefault(part, Set.of()));
    }
    static synchronized void renderLogInstalled() { renderLogInstalled = true; }
    static synchronized void renderError(String message) {
        if (renderErrors.size() == 1024) renderErrorsDroppedThrough = renderErrors.removeFirst().tick();
        String safe = message.replace(System.getenv("MODDEDMC_TESTKIT_TOKEN"), "[redacted]");
        renderErrors.addLast(new Event("render", safe.substring(0, Math.min(safe.length(), 512)), tick));
    }
    static synchronized List<String> renderErrors(long since) {
        if (!renderLogInstalled || since <= renderErrorsDroppedThrough) return null;
        return renderErrors.stream().filter(e -> e.tick() >= since).map(Event::id).toList();
    }
}
