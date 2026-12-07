package dev.moddedmc.companion;

import com.google.gson.JsonParser;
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
    private static final int MAX_PACKET = 1024;
    private static final long LEASE = 60;
    private static final Map<Integer, Timed> STATES = new HashMap<>();
    private static final Map<Integer, State> FALLBACKS = new HashMap<>();
    private static ClientLevel level;

    public record Fallback(int entity, UUID uuid) {}

    public record State(int entity, UUID uuid, Identifier kind, String pose, String variant, String overlay,
                        long age, Fallback fallback) {}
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

    private record Timed(State state, long received) {}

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
            var previous = STATES.put(state.entity(), new Timed(state, level.getGameTime()));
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
                        || (entity != null && (entity.isRemoved() || !entity.getUUID().equals(timed.state().uuid())));
                if (expired && timed.state().fallback() != null)
                    FALLBACKS.remove(timed.state().fallback().entity(), timed.state());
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
        if (elapsed > LEASE) return null;
        var state = timed.state();
        return new State(state.entity(), state.uuid(), state.kind(), state.pose(), state.variant(),
                state.overlay(), state.age() + elapsed, state.fallback());
    }

    /** The server's logical entity identity, even when the wire uses a vanilla carrier. */
    public static Identifier registryIdentity(Entity entity) {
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
            if (data.get("version").getAsInt() != 1) return null;
            int entity = data.get("entity").getAsInt();
            var uuid = UUID.fromString(data.get("uuid").getAsString());
            var kind = Identifier.tryParse(data.get("kind").getAsString());
            var pose = data.get("pose").getAsString();
            var variant = data.get("variant").getAsString();
            var overlay = data.has("overlay") ? data.get("overlay").getAsString() : "";
            long age = data.get("age").getAsLong();
            if (entity < 0 || kind == null || !name(pose) || !name(variant) || !name(overlay)
                    || age < 0 || age > 0xffffffffL) return null;
            Fallback fallback = null;
            var rawFallback = data.get("fallback");
            if (rawFallback != null && !rawFallback.isJsonNull()) {
                var pair = rawFallback.getAsJsonArray();
                if (pair.size() != 2) return null;
                int id = pair.get(0).getAsInt();
                if (id < 0 || id == entity) return null;
                fallback = new Fallback(id, UUID.fromString(pair.get(1).getAsString()));
            }
            return new State(entity, uuid, kind, pose, variant, overlay, age, fallback);
        } catch (RuntimeException ignored) {
            return null;
        }
    }

    private static boolean name(String name) {
        return name.matches("[A-Za-z0-9_.-]{0,64}");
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
