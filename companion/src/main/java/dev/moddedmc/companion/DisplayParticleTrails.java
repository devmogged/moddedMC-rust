package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.WeakHashMap;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.FileToIdConverter;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.phys.Vec3;

/** Local display trails use the tracked trajectory rather than per-particle network packets. */
final class DisplayParticleTrails {
    private static final FileToIdConverter FILES = FileToIdConverter.json("moddedmc/rigs");
    private static final FileToIdConverter PARTS = FileToIdConverter.json("items/moddedmc/parts");
    private static final Map<ItemDisplay, Integer> lastPulse = new WeakHashMap<>();
    private static Map<Identifier, Pulse> pulses = Map.of();
    private static Map<Identifier, List<Layer>> definitions;
    private static Map<UUID, Vec3> previous = Map.of();
    private static ClientLevel level;

    record Pulse(Identifier particle, boolean[] ticks, double radius, double height) {
        static Pulse read(JsonObject row) {
            int period = row.get("period").getAsInt();
            var times = row.getAsJsonArray("ticks");
            double radius = number(row, "radius", 0);
            double height = number(row, "height", 0);
            if (period < 1 || period > 1200 || times.isEmpty() || times.size() > period
                    || radius < 0 || radius > 8 || Math.abs(height) > 8)
                throw new IllegalArgumentException("Invalid display pulse");
            var ticks = new boolean[period];
            for (var time : times) {
                int tick = time.getAsInt();
                if (tick < 0 || tick >= period) throw new IllegalArgumentException("Invalid pulse tick");
                ticks[tick] = true;
            }
            return new Pulse(Identifier.parse(row.get("particle").getAsString()), ticks, radius, height);
        }

        boolean emit(Minecraft client, ItemDisplay display) {
            int age = display.tickCount;
            if (!ticks[Math.floorMod(age, ticks.length)] || lastPulse.getOrDefault(display, -1) == age) return false;
            lastPulse.put(display, age);
            var center = display.position().add(0, height, 0);
            for (var face : Direction.Plane.HORIZONTAL) {
                var direction = new Vec3(face.getStepX(), 0, face.getStepZ());
                CustomParticles.emitLocal(client, particle, center.add(direction.scale(radius)), direction, 1);
            }
            return true;
        }
    }

    record Layer(Identifier particle, int samples, double spread, double radialMin, double radialAdd,
                 double drift, double motion, double rise, int every, float size, boolean head) {
        static Layer read(JsonObject row) {
            var layer = new Layer(Identifier.parse(row.get("particle").getAsString()),
                    row.get("samples").getAsInt(), number(row, "spread", 0),
                    number(row, "radial_min", 0), number(row, "radial_max_add", 0),
                    number(row, "drift", 0), number(row, "motion", 0), number(row, "rise", 0),
                    (int)number(row, "every", 1), (float)number(row, "size", 1),
                    row.has("head") && row.get("head").getAsBoolean());
            if (layer.samples < 1 || layer.samples > 32 || layer.every < 1 || layer.every > 32
                    || layer.spread < 0 || layer.spread > 8 || layer.radialMin < 0 || layer.radialMin > 8
                    || layer.radialAdd < 0 || layer.radialAdd > 8 || Math.abs(layer.drift) > 2
                    || Math.abs(layer.motion) > 2 || Math.abs(layer.rise) > 2 || layer.size <= 0 || layer.size > 8) {
                throw new IllegalArgumentException("Invalid display particle trail");
            }
            return layer;
        }
    }

    private static double number(JsonObject row, String key, double fallback) {
        double result = row.has(key) ? row.get(key).getAsDouble() : fallback;
        if (!Double.isFinite(result)) throw new IllegalArgumentException(key);
        return result;
    }

    static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.fromNamespaceAndPath("moddedmc", "display_particle_trails"),
                (ResourceManagerReloadListener) resources -> {
                    definitions = null;
                    previous = Map.of();
                });
        ClientTickEvents.END_CLIENT_TICK.register(DisplayParticleTrails::tick);
    }

    private static Map<Identifier, List<Layer>> load(Minecraft client) {
        var found = new HashMap<Identifier, List<Layer>>();
        FILES.listMatchingResources(client.getResourceManager()).forEach((file, resource) -> {
            try (var reader = resource.openAsReader()) {
                var rig = JsonParser.parseReader(reader).getAsJsonObject();
                if (!rig.has("projectile_trail")) return;
                var rows = rig.getAsJsonArray("projectile_trail");
                if (rows.isEmpty() || rows.size() > 16) return;
                var layers = new ArrayList<Layer>();
                int samples = 0;
                for (var row : rows) {
                    var layer = Layer.read(row.getAsJsonObject());
                    samples += layer.samples;
                    layers.add(layer);
                }
                if (samples <= 128) found.put(FILES.fileToId(file), List.copyOf(layers));
            } catch (IOException | RuntimeException ignored) {}
        });
        var emitters = new HashMap<Identifier, Pulse>();
        PARTS.listMatchingResources(client.getResourceManager()).forEach((file, resource) -> {
            try (var reader = resource.openAsReader()) {
                var part = JsonParser.parseReader(reader).getAsJsonObject();
                if (!part.has("horizontal_pulse")) return;
                var id = PARTS.fileToId(file);
                emitters.put(id.withPath("moddedmc/parts/" + id.getPath()),
                        Pulse.read(part.getAsJsonObject("horizontal_pulse")));
            } catch (IOException | RuntimeException ignored) {}
        });
        pulses = Map.copyOf(emitters);
        return Map.copyOf(found);
    }

    private static void tick(Minecraft client) {
        if (client.level != level || !Companion.negotiated()) {
            previous = Map.of();
            lastPulse.clear();
            level = client.level;
        }
        if (!Companion.negotiated() || level == null || client.isPaused()) return;
        if (definitions == null) definitions = load(client);
        if (definitions.isEmpty() && pulses.isEmpty()) return;
        var next = new HashMap<UUID, Vec3>();
        var random = level.getRandom();
        int budget = 4096;
        for (var entity : level.entitiesForRendering()) {
            if (!(entity instanceof ItemDisplay display) || display.isRemoved()) continue;
            var state = display.itemRenderState();
            if (state == null) continue;
            var model = state.itemStack().get(DataComponents.ITEM_MODEL);
            if (model == null) continue;
            var pulse = pulses.get(model);
            if (pulse != null && budget >= 4 && pulse.emit(client, display)) budget -= 4;
            var layers = definitions.get(model);
            if (layers == null || next.size() >= 128) continue;
            var center = display.position();
            var old = previous.get(display.getUUID());
            next.put(display.getUUID(), center);
            if (old == null) continue;
            var motion = center.subtract(old);
            if (!motion.isFinite() || motion.lengthSqr() > 4096 || motion.lengthSqr() < 1e-8) continue;
            var forward = motion.normalize();
            var right = forward.cross(Math.abs(forward.y) > .99 ? new Vec3(1, 0, 0) : new Vec3(0, 1, 0)).normalize();
            var up = right.cross(forward).normalize();
            for (var layer : layers) {
                for (int sample = 0; sample < layer.samples && budget > 0; sample += layer.every) {
                    var origin = layer.head ? center : center.subtract(motion.scale((sample + random.nextDouble()) / layer.samples));
                    Vec3 jitter;
                    if (layer.radialAdd > 0) {
                        double angle = random.nextDouble() * Math.PI * 2;
                        double radius = layer.radialMin + random.nextDouble() * layer.radialAdd;
                        jitter = right.scale(Math.cos(angle) * radius).add(up.scale(Math.sin(angle) * radius));
                    } else {
                        jitter = new Vec3(random.nextDouble() - .5, random.nextDouble() - .5,
                                random.nextDouble() - .5).scale(layer.spread);
                    }
                    var drift = motion.scale(layer.motion).add(jitter.scale(layer.drift)).add(0, layer.rise, 0);
                    CustomParticles.emitLocal(client, layer.particle, origin.add(jitter), drift, layer.size);
                    budget--;
                }
            }
        }
        previous = next;
    }
}
