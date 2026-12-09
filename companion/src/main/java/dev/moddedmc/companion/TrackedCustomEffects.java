package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import java.util.UUID;
import java.util.function.IntFunction;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;

/** Effects of visible tracked entities, without using vanilla registry slots. */
public final class TrackedCustomEffects {
    private static final int MAX_PACKET = 65_536;
    private static final long LEASE = 45;
    private static final Cache CACHE = new Cache();
    private static ClientLevel level;

    private TrackedCustomEffects() {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            synchronized (CACHE) {
                updateLevel(client);
                if (!Companion.customEffectsNegotiated() || level == null) return;
                var snapshot = decode(packet.bytes());
                if (snapshot == null) return;
                var entity = level.getEntity(snapshot.entity());
                // Never keep a snapshot for an entity not currently tracked by this client.
                if (entity == null || entity.isRemoved() || !entity.getUUID().equals(snapshot.uuid())) return;
                CACHE.apply(snapshot, entity, level.getGameTime());
            }
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            synchronized (CACHE) {
                updateLevel(client);
                if (level != null) CACHE.prune(level.getGameTime(), level::getEntity);
            }
        });
    }

    static void clear() {
        synchronized (CACHE) {
            CACHE.clear();
            level = null;
        }
    }

    private static void updateLevel(Minecraft client) {
        if (level != client.level) {
            CACHE.clear();
            level = client.level;
        }
    }

    /** Returns the amplifier of this exact live entity, or -1 when absent. */
    public static int amplifier(Entity entity, Identifier effect) {
        var client = Minecraft.getInstance();
        if (!Companion.customEffectsNegotiated() || client.level == null || entity.isRemoved()) return -1;
        long now = client.level.getGameTime();
        if (entity == client.player) return CustomEffects.amplifier(effect, now);
        synchronized (CACHE) {
            updateLevel(client);
            if (level == null || level.getEntity(entity.getId()) != entity) return -1;
            return CACHE.amplifier(entity.getId(), entity.getUUID(), entity, effect, now);
        }
    }

    record Effect(Identifier id, int duration, int amplifier) {}
    record Snapshot(int entity, UUID uuid, Map<Identifier, Effect> effects) {}

    static Snapshot decode(byte[] bytes) {
        if (bytes.length == 0 || bytes.length > MAX_PACKET) return null;
        try {
            var root = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
            if (integer(root.get("version")) != 1) return null;
            int entity = integer(root.get("entity"));
            if (entity < 0) return null;
            String uuidText = string(root.get("uuid"));
            UUID uuid = UUID.fromString(uuidText);
            if (!uuid.toString().equalsIgnoreCase(uuidText)) return null;
            var entries = root.getAsJsonArray("effects");
            if (entries.size() > 128) return null;
            Map<Identifier, Effect> effects = new HashMap<>();
            for (var item : entries) {
                var value = item.getAsJsonObject();
                String name = string(value.get("id"));
                if (name.length() > 256 || !name.contains(":")) return null;
                Identifier id = Identifier.tryParse(name);
                int duration = integer(value.get("duration"));
                int amplifier = integer(value.get("amplifier"));
                if (id == null || id.getNamespace().equals("minecraft") || duration < -1
                        || amplifier < 0 || amplifier > 255) return null;
                if (effects.putIfAbsent(id, new Effect(id, duration, amplifier)) != null) return null;
            }
            return new Snapshot(entity, uuid, Map.copyOf(effects));
        } catch (RuntimeException ignored) {
            return null;
        }
    }

    private static int integer(JsonElement value) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber()) throw new IllegalArgumentException();
        return value.getAsBigDecimal().intValueExact();
    }

    private static String string(JsonElement value) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isString()) throw new IllegalArgumentException();
        return value.getAsString();
    }

    private record Timed(Snapshot snapshot, Object identity, long received) {
        boolean leased(long now) {
            return now >= received && now - received <= LEASE;
        }

        boolean active(Effect effect, long now) {
            return effect.duration() < 0 || now - received < effect.duration();
        }
    }

    /** Pure cache logic, with live identity supplied by the client world. */
    static final class Cache {
        private final Map<Integer, Timed> states = new HashMap<>();

        void apply(Snapshot snapshot, Object identity, long now) {
            if (snapshot.effects().isEmpty()) states.remove(snapshot.entity());
            else states.put(snapshot.entity(), new Timed(snapshot, identity, now));
        }

        int amplifier(int id, UUID uuid, Object identity, Identifier effect, long now) {
            var timed = states.get(id);
            if (timed == null || timed.identity() != identity || !timed.snapshot().uuid().equals(uuid)
                    || !timed.leased(now)) return -1;
            var instance = timed.snapshot().effects().get(effect);
            return instance != null && timed.active(instance, now) ? instance.amplifier() : -1;
        }

        void prune(long now, IntFunction<?> live) {
            states.entrySet().removeIf(entry -> {
                var timed = entry.getValue();
                return timed.identity() != live.apply(entry.getKey()) || !timed.leased(now)
                        || timed.snapshot().effects().values().stream().noneMatch(effect -> timed.active(effect, now));
            });
        }

        void clear() { states.clear(); }
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "entity_effects"));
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
