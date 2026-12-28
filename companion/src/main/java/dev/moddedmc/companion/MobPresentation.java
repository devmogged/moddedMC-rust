package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonParser;
import com.google.gson.JsonObject;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import java.util.UUID;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;

/** Public, transient visual state. Neither the entity ID nor the UUID alone identifies a carrier. */
public final class MobPresentation {
    private static final int MAX_PACKET = 32768;
    private static final long LEASE = 600;
    private static final Map<Integer, Timed> STATES = new HashMap<>();
    private static final Map<Integer, State> FALLBACKS = new HashMap<>();
    private static ClientLevel level;

    public record Fallback(int entity, UUID uuid) {}

    public enum ActorOrientation { MOTION, UPRIGHT }
    public enum ActorMaterial { CUTOUT, TRANSLUCENT }

    /** Optional visual-only fields; an absent profile preserves the original flight renderer. */
    public record ActorStyle(ActorOrientation orientation, ActorMaterial material, int argb) {
        public static final ActorStyle LEGACY =
                new ActorStyle(ActorOrientation.MOTION, ActorMaterial.CUTOUT, -1);
    }

    public record State(int entity, UUID uuid, Identifier kind, String pose, String variant, String overlay,
                        long age, Fallback fallback, Map<String, PartTransform> parts,
                        Map<String, PartTransform> previousParts, long partElapsed,
                        Scatter scatter, Scatter previousScatter, ActorStyle actorStyle) {
        public State(int entity, UUID uuid, Identifier kind, String pose, String variant, String overlay,
                     long age, Fallback fallback, Map<String, PartTransform> parts,
                     Map<String, PartTransform> previousParts, long partElapsed, Scatter scatter,
                     Scatter previousScatter) {
            this(entity, uuid, kind, pose, variant, overlay, age, fallback, parts, previousParts,
                    partElapsed, scatter, previousScatter, ActorStyle.LEGACY);
        }

        public State(int entity, UUID uuid, Identifier kind, String pose, String variant, String overlay,
                     long age, Fallback fallback, Map<String, PartTransform> parts,
                     Map<String, PartTransform> previousParts, long partElapsed) {
            this(entity, uuid, kind, pose, variant, overlay, age, fallback, parts, previousParts, partElapsed, null, null);
        }
        public Map<String, PartTransform> sampledParts(float delta) {
            if (parts.isEmpty() || previousParts.isEmpty() || partElapsed >= 1) return parts;
            float t = Math.clamp(partElapsed + delta, 0, 1);
            var sample = new HashMap<String, PartTransform>();
            parts.forEach((name, current) -> sample.put(name,
                    current.interpolate(previousParts.getOrDefault(name, current), t)));
            return Map.copyOf(sample);
        }

        public ScatterFrame sampledScatter(float delta) {
            if (scatter == null) return null;
            return new ScatterFrame(scatter, previousScatter, Math.clamp(partElapsed + delta, 0, 1));
        }
    }

    /** Compact one-based instance range. No allocation or iteration depends on the transmitted count. */
    public record Scatter(String part, long first, long last, long previousLast, long seed, long ticks,
                          float progress, float spread, float bob, float[] basis, Vector origin, Vector scale) {
        boolean contains(long index) { return index >= first && index <= last; }

        private float component(int hash, long index, float frequency, float phase, float blend) {
            float offset = ((hash >>> 8) / 16777216f - 0.5f) * spread * blend;
            return offset + bob * (float) Math.sin((float) index + (float) ticks * frequency + phase);
        }

        void sample(long index, float[] frequency, float[] phase, float[] out) {
            int hash = (int) seed ^ (int) (index - 1) * 0x85ebca6b;
            float blend = index > previousLast ? progress : 1;
            hash = hash * 1664525 + 1013904223;
            float x = component(hash, index, frequency[0], phase[0], blend);
            hash = hash * 1664525 + 1013904223;
            float y = component(hash, index, frequency[1], phase[1], blend);
            hash = hash * 1664525 + 1013904223;
            float z = component(hash, index, frequency[2], phase[2], blend);
            out[0] = origin.x() + basis[0] * x + basis[1] * y + basis[2] * z;
            out[1] = origin.y() + basis[3] * x + basis[4] * y + basis[5] * z;
            out[2] = origin.z() + basis[6] * x + basis[7] * y + basis[8] * z;
            out[3] = scale.x();
            out[4] = scale.y();
            out[5] = scale.z();
        }
    }

    public record ScatterFrame(Scatter current, Scatter previous, float fraction) {
        void sample(long index, float[] frequency, float[] phase, float[] out, float[] scratch) {
            current.sample(index, frequency, phase, out);
            if (fraction >= 1 || previous == null || !current.part().equals(previous.part())
                    || current.seed() != previous.seed() || !previous.contains(index)) return;
            previous.sample(index, frequency, phase, scratch);
            for (int i = 0; i < 6; i++) out[i] = scratch[i] + (out[i] - scratch[i]) * fraction;
        }
    }

    public record Vector(float x, float y, float z) {
        Vector interpolate(Vector from, float t) {
            return new Vector(from.x + (x - from.x) * t, from.y + (y - from.y) * t,
                    from.z + (z - from.z) * t);
        }
    }

    public record PartTransform(Vector translation, Vector rotation, Vector scale, Vector uvScale, boolean visible) {
        public PartTransform(Vector translation, Vector rotation, Vector scale, boolean visible) {
            this(translation, rotation, scale, new Vector(1, 1, 1), visible);
        }
        PartTransform interpolate(PartTransform from, float t) {
            return new PartTransform(translation.interpolate(from.translation, t),
                    new Vector(angle(from.rotation.x, rotation.x, t), angle(from.rotation.y, rotation.y, t),
                            angle(from.rotation.z, rotation.z, t)), scale.interpolate(from.scale, t),
                    uvScale.interpolate(from.uvScale, t), visible);
        }
        private static float angle(float from, float to, float t) {
            return from + (float) Math.IEEEremainder(to - from, 2 * Math.PI) * t;
        }
    }
    public record Horizontal(float yaw, boolean faceDown) {
        public static Horizontal of(Entity entity, State state) {
            if (state == null || !state.kind().equals(ACTOR_VISUAL)) return null;
            return switch (state.pose()) {
                case "face_down" -> new Horizontal(entity.getYRot(), true);
                case "face_up" -> new Horizontal(entity.getYRot(), false);
                default -> null;
            };
        }
    }

    public interface HorizontalHolder {
        Horizontal moddedmc$horizontal();
        void moddedmc$horizontal(Horizontal pose);
    }

    private static final Identifier ACTOR_VISUAL = Identifier.fromNamespaceAndPath("moddedmc", "actor_visual");

    private record Timed(State state, long received, Map<String, PartTransform> previousParts,
                         Scatter previousScatter, Entity carrier) {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            updateLevel(client);
            if (!Companion.negotiated() || level == null) return;
            var state = decode(packet.bytes());
            if (state == null) return;
            var entity = level.getEntity(state.entity());
            if (entity != null && !entity.getUUID().equals(state.uuid())) return;
            var previous = STATES.get(state.entity());
            long now = level.getGameTime();
            boolean consecutive = previous != null && previous.state().uuid().equals(state.uuid())
                    && previous.state().kind().equals(state.kind()) && now - previous.received() <= 1
                    && (previous.carrier() == null || previous.carrier() == entity);
            var previousParts = consecutive ? previous.state().parts() : state.parts();
            var previousScatter = consecutive ? previous.state().scatter() : state.scatter();
            STATES.put(state.entity(), new Timed(state, now, previousParts, previousScatter, entity));
            if (previous != null && previous.state().fallback() != null)
                FALLBACKS.remove(previous.state().fallback().entity(), previous.state());
            if (state.fallback() != null) FALLBACKS.put(state.fallback().entity(), state);
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            updateLevel(client);
            if (level == null) return;
            long now = level.getGameTime();
            STATES.entrySet().removeIf(pair -> {
                var timed = pair.getValue();
                var entity = level.getEntity(pair.getKey());
                boolean expired = now - timed.received() > LEASE
                        || (timed.carrier() != null && timed.carrier() != entity)
                        || (entity != null && (entity.isRemoved() || !entity.getUUID().equals(timed.state().uuid())));
                if (expired && timed.state().fallback() != null)
                    FALLBACKS.remove(timed.state().fallback().entity(), timed.state());
                if (!expired && entity != null && timed.carrier() == null)
                    pair.setValue(new Timed(timed.state(), timed.received(), timed.previousParts(),
                            timed.previousScatter(), entity));
                return expired;
            });
        });
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> clear());
    }

    private static void updateLevel(Minecraft client) {
        if (level != client.level) {
            clear();
            level = client.level;
        }
    }

    private static void clear() {
        STATES.clear();
        FALLBACKS.clear();
        level = null;
    }

    /** A renderer may use the returned pose and elapsed server ticks only for this exact entity. */
    public static State state(Entity entity) {
        updateLevel(Minecraft.getInstance());
        if (level == null || entity.isRemoved() || level.getEntity(entity.getId()) != entity) return null;
        var timed = STATES.get(entity.getId());
        if (timed == null || !entity.getUUID().equals(timed.state().uuid())) return null;
        long elapsed = Math.max(0, level.getGameTime() - timed.received());
        if (elapsed > LEASE || (timed.carrier() != null && timed.carrier() != entity)) return null;
        if (timed.carrier() == null)
            STATES.put(entity.getId(), new Timed(timed.state(), timed.received(), timed.previousParts(),
                    timed.previousScatter(), entity));
        var state = timed.state();
        return new State(state.entity(), state.uuid(), state.kind(), state.pose(), state.variant(),
                state.overlay(), state.age() + elapsed, state.fallback(), state.parts(),
                timed.previousParts(), elapsed, state.scatter(), timed.previousScatter(), state.actorStyle());
    }

    static Identifier trackedKind(Entity entity) {
        if (entity instanceof MobIdentity.Holder holder && Companion.canUseMobIdentity()) {
            var identity = holder.moddedmc$mobIdentity();
            if (identity != null && !entity.isRemoved() && identity.matches(entity.getId(), entity.getUUID())
                    && Minecraft.getInstance().level == entity.level()) return identity.kind();
        }
        return null;
    }

    /** The server's logical entity identity, even when the wire uses a vanilla carrier. */
    public static Identifier registryIdentity(Entity entity) {
        var kind = trackedKind(entity);
        if (kind != null) return kind;
        return registryIdentity(state(entity), BuiltInRegistries.ENTITY_TYPE.getKey(entity.getType()));
    }

    static Identifier registryIdentity(State state, Identifier carrier) {
        return state == null || ACTOR_VISUAL.equals(state.kind()) ? carrier : state.kind();
    }

    public static boolean replacesFallback(Entity display) {
        updateLevel(Minecraft.getInstance());
        if (level == null || !Companion.negotiated() || !(display instanceof net.minecraft.world.entity.Display.BlockDisplay))
            return false;
        var link = FALLBACKS.get(display.getId());
        if (link == null || !display.getUUID().equals(link.fallback().uuid())) return false;
        var projectile = level.getEntity(link.entity());
        if (!(projectile instanceof net.minecraft.world.entity.Interaction)
                || !link.uuid().equals(projectile.getUUID())) return false;
        var state = state(projectile);
        return state != null && MobModels.hasProjectileModel(state);
    }

    static State decode(byte[] bytes) {
        if (bytes.length == 0 || bytes.length > MAX_PACKET) return null;
        try {
            var data = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
            if (unsigned(data, "version") != 1) return null;
            int entity = networkId(data.get("entity"));
            var uuid = UUID.fromString(data.get("uuid").getAsString());
            var kind = Identifier.tryParse(data.get("kind").getAsString());
            var pose = data.get("pose").getAsString();
            var variant = data.get("variant").getAsString();
            var overlay = data.has("overlay") ? data.get("overlay").getAsString() : "";
            long age = unsigned(data, "age");
            if (entity < 0 || kind == null || !name(pose) || !name(variant) || !name(overlay)) return null;
            Fallback fallback = null;
            var rawFallback = data.get("fallback");
            if (rawFallback != null && !rawFallback.isJsonNull()) {
                var pair = rawFallback.getAsJsonArray();
                if (pair.size() != 2) return null;
                int id = networkId(pair.get(0));
                if (id < 0 || id == entity) return null;
                fallback = new Fallback(id, UUID.fromString(pair.get(1).getAsString()));
            }
            var parts = new HashMap<String, PartTransform>();
            if (data.has("parts")) {
                var entries = data.getAsJsonObject("parts").entrySet();
                if (entries.size() > 64) return null;
                for (var entry : entries) {
                    if (entry.getKey().isEmpty() || !name(entry.getKey())) return null;
                    var sample = entry.getValue().getAsJsonObject();
                    if (!sample.get("visible").isJsonPrimitive()
                            || !sample.getAsJsonPrimitive("visible").isBoolean()) return null;
                    parts.put(entry.getKey(), new PartTransform(
                            vector(sample.getAsJsonArray("translation"), -4096, 4096),
                            vector(sample.getAsJsonArray("rotation"), -4096, 4096),
                            vector(sample.getAsJsonArray("scale"), 0, 16),
                            sample.has("uv_scale") ? uvScale(sample.getAsJsonArray("uv_scale")) : new Vector(1, 1, 1),
                            sample.get("visible").getAsBoolean()));
                }
            }
            var scatter = data.has("scatter") ? decodeScatter(data.getAsJsonObject("scatter")) : null;
            var actorStyle = data.has("actor") ? decodeActorStyle(data.getAsJsonObject("actor")) : ActorStyle.LEGACY;
            return new State(entity, uuid, kind, pose, variant, overlay, age, fallback,
                    Map.copyOf(parts), Map.of(), 1, scatter, null, actorStyle);
        } catch (RuntimeException ignored) {
            return null;
        }
    }

    private static ActorStyle decodeActorStyle(JsonObject actor) {
        if (unsigned(actor, "version") != 1)
            throw new IllegalArgumentException("unsupported actor style version");
        var orientationField = actor.get("orientation");
        var materialField = actor.get("material");
        if (!orientationField.isJsonPrimitive() || !orientationField.getAsJsonPrimitive().isString()
                || !materialField.isJsonPrimitive() || !materialField.getAsJsonPrimitive().isString())
            throw new IllegalArgumentException("actor style selector");
        var orientation = switch (orientationField.getAsString()) {
            case "motion" -> ActorOrientation.MOTION;
            case "upright" -> ActorOrientation.UPRIGHT;
            default -> throw new IllegalArgumentException("actor orientation");
        };
        var material = switch (materialField.getAsString()) {
            case "cutout" -> ActorMaterial.CUTOUT;
            case "translucent" -> ActorMaterial.TRANSLUCENT;
            default -> throw new IllegalArgumentException("actor material");
        };
        int argb = (int) unsigned(actor, "argb");
        if (material == ActorMaterial.CUTOUT && (argb >>> 24) != 255)
            throw new IllegalArgumentException("cutout actor tint must be opaque");
        return new ActorStyle(orientation, material, argb);
    }

    private static boolean name(String name) {
        return name.matches("[A-Za-z0-9_.-]{0,64}");
    }

    private static int networkId(JsonElement raw) {
        if (!raw.isJsonPrimitive() || !raw.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("entity network id");
        return raw.getAsBigDecimal().intValueExact();
    }

    private static long unsigned(JsonObject object, String key) {
        var raw = object.get(key);
        if (!raw.isJsonPrimitive() || !raw.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("scatter integer");
        long value = raw.getAsBigDecimal().longValueExact();
        if (value < 0 || value > 0xffffffffL) throw new IllegalArgumentException("scatter integer");
        return value;
    }

    private static float bounded(JsonObject object, String key, float max) {
        var raw = object.get(key);
        if (!raw.isJsonPrimitive() || !raw.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("scatter coordinate");
        float value = raw.getAsFloat();
        if (!Float.isFinite(value) || value < 0 || value > max)
            throw new IllegalArgumentException("scatter coordinate");
        return value;
    }

    private static Scatter decodeScatter(JsonObject object) {
        String part = object.get("part").getAsString();
        long first = unsigned(object, "first"), last = unsigned(object, "last");
        if (part.isEmpty() || !name(part) || first == 0 || last < first)
            throw new IllegalArgumentException("scatter range");
        return new Scatter(part, first, last, unsigned(object, "previous_last"), unsigned(object, "seed"),
                unsigned(object, "ticks"), bounded(object, "progress", 1), bounded(object, "spread", 16),
                bounded(object, "bob", 16), coordinates(object.getAsJsonArray("basis"), 9, -256, 256),
                vector(object.getAsJsonArray("origin"), -256, 256), vector(object.getAsJsonArray("scale"), 0, 16));
    }

    private static Vector vector(com.google.gson.JsonArray values, float min, float max) {
        float[] result = coordinates(values, 3, min, max);
        return new Vector(result[0], result[1], result[2]);
    }

    private static float[] coordinates(com.google.gson.JsonArray values, int length, float min, float max) {
        if (values.size() != length) throw new IllegalArgumentException("part vector");
        float[] result = new float[length];
        for (int i = 0; i < result.length; i++) {
            var value = values.get(i);
            if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber())
                throw new IllegalArgumentException("part coordinate");
            result[i] = value.getAsFloat();
            if (!Float.isFinite(result[i]) || result[i] < min || result[i] > max)
                throw new IllegalArgumentException("part coordinate");
        }
        return result;
    }

    private static Vector uvScale(com.google.gson.JsonArray values) {
        if (values.size() != 2) throw new IllegalArgumentException("part UV scale");
        var coordinates = values.deepCopy();
        coordinates.add(1);
        return vector(coordinates, 0, 16);
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "mob_presentation"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > MAX_PACKET) {
                        buf.skipBytes(buf.readableBytes());
                        return new Packet(new byte[0]);
                    }
                    byte[] bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
