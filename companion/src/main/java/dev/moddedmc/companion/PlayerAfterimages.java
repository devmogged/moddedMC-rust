package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.AbstractClientPlayer;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.Vec3;

/** Player-position history and fixed-path echoes for the two released Tempest abilities. */
public final class PlayerAfterimages {
    private static final Map<Integer, Trail> TRAILS = new HashMap<>();
    private static Object level;
    private static final float[] DODGE = {.42f, .27f, .14f};
    private static final float[] DASH = {.58f, .43f, .30f, .18f, .10f};
    public record Echo(Vec3 offset, float alpha) {}
    private record Point(Vec3 position, float alpha) {}

    private static final class Trail {
        final UUID uuid;
        final float[] opacity;
        final ArrayDeque<Vec3> history = new ArrayDeque<>();
        final List<Point> settled = new ArrayList<>();
        int capture, fade = 8;

        Trail(AbstractClientPlayer player, boolean fixed, Vec3 origin, Vec3 destination) {
            uuid = player.getUUID();
            opacity = fixed ? DASH : DODGE;
            capture = fixed ? 0 : 6;
            if (fixed) {
                for (int i = 0; i < opacity.length; i++) {
                    settled.add(new Point(origin.lerp(destination, 1 - (i + 1d) / (opacity.length + 1)), opacity[i]));
                }
            } else {
                for (int i = 0; i < opacity.length + 3; i++) history.add(player.position());
            }
        }

        void tick(Vec3 position) {
            if (capture == 0) {
                fade--;
                return;
            }
            history.add(position);
            while (history.size() > opacity.length + 3) history.removeFirst();
            if (--capture == 0) {
                var positions = List.copyOf(history);
                for (int i = 0; i < opacity.length; i++) {
                    settled.add(new Point(positions.get(positions.size() - 2 - i), opacity[i]));
                }
            }
        }

        List<Echo> echoes(Vec3 position, float partial) {
            var result = new ArrayList<Echo>(opacity.length);
            if (capture > 0) {
                var positions = List.copyOf(history);
                for (int i = 0; i < opacity.length; i++) {
                    int to = positions.size() - 2 - i;
                    add(result, positions.get(to - 1).lerp(positions.get(to), partial), position, opacity[i]);
                }
            } else {
                for (var point : settled) add(result, point.position(), position, point.alpha() * fade / 8f);
            }
            return result;
        }

        private static void add(List<Echo> result, Vec3 point, Vec3 position, float alpha) {
            var offset = point.subtract(position);
            if (offset.lengthSqr() >= .35 * .35 && alpha > .02f) result.add(new Echo(offset, alpha));
        }
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            if (!Companion.negotiated() || client.level == null) return;
            resetWorld(client);
            try {
                var data = JsonParser.parseString(new String(packet.bytes(), StandardCharsets.UTF_8)).getAsJsonObject();
                int id = data.get("entity").getAsInt(), profile = data.get("profile").getAsInt();
                if (profile < 0 || profile > 1 || !(client.level.getEntity(id) instanceof AbstractClientPlayer player)) return;
                Vec3 origin = vector(data.get("origin")), destination = vector(data.get("destination"));
                if (origin == null || destination == null || origin.distanceToSqr(destination) > 64 * 64) return;
                TRAILS.put(id, new Trail(player, profile == 1, origin, destination));
            } catch (RuntimeException ignored) {}
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            resetWorld(client);
            if (client.level == null || client.isPaused()) return;
            TRAILS.entrySet().removeIf(entry -> {
                var trail = entry.getValue();
                if (!(client.level.getEntity(entry.getKey()) instanceof AbstractClientPlayer player)
                        || !player.isAlive() || !player.getUUID().equals(trail.uuid)) return true;
                trail.tick(player.position());
                return trail.capture == 0 && trail.fade <= 0;
            });
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> TRAILS.clear());
    }

    private static Vec3 vector(JsonElement value) {
        var array = value.getAsJsonArray();
        if (array.size() != 3) return null;
        double x = array.get(0).getAsDouble(), y = array.get(1).getAsDouble(), z = array.get(2).getAsDouble();
        return Double.isFinite(x) && Double.isFinite(y) && Double.isFinite(z) ? new Vec3(x, y, z) : null;
    }

    private static void resetWorld(Minecraft client) {
        if (level != client.level) {
            level = client.level;
            TRAILS.clear();
        }
    }

    public static List<Echo> echoes(int id, Vec3 position, float partial) {
        var client = Minecraft.getInstance();
        var trail = TRAILS.get(id);
        if (trail == null || client.level == null || client.level != level
                || !(client.level.getEntity(id) instanceof AbstractClientPlayer player)
                || !player.getUUID().equals(trail.uuid)
                || (player == client.player && client.options.getCameraType().isFirstPerson())) return List.of();
        return trail.echoes(position, partial);
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "player_afterimage"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > 1024) { buf.skipBytes(buf.readableBytes()); return new Packet(new byte[0]); }
                    byte[] bytes = new byte[buf.readableBytes()]; buf.readBytes(bytes); return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
