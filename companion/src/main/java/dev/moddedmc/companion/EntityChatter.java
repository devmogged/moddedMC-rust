package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import java.util.WeakHashMap;
import java.util.concurrent.ThreadLocalRandom;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientEntityEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.resources.sounds.SimpleSoundInstance;
import net.minecraft.core.Holder;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.chat.Component;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.world.entity.Entity;

/** Entity-scoped translated overhead text with a typewriter reveal and optional voice blip. */
public final class EntityChatter {
    private static final Map<Integer, Line> LINES = new HashMap<>();
    private static final Map<Entity, Reveal> REVEALS = new WeakHashMap<>();
    private static Object level;
    private static final class Line {
        final String key, name, sound;
        long until;
        Line(String key, String name, String sound) {
            this.key = key; this.name = name; this.sound = sound;
        }
    }
    // Rendering starts the typewriter, not receipt of the synchronized text.
    // Like the original renderer, a repeated resolved string on the same entity
    // retains its progress even if the synchronized text was temporarily empty.
    static final class Reveal {
        final String text;
        final long started;
        long lastBlip;
        int voiced;
        Reveal(String text, long now) {
            this.text = text;
            started = now;
        }
        int visibleCount(long now) {
            return Math.min(text.codePointCount(0, text.length()), (int)((now - started) / 42_000_000L));
        }
        boolean nextBlip(int count, long now) {
            if (now - lastBlip < 34_000_000L || count <= voiced) return false;
            while (voiced < count) {
                int i = voiced++;
                int cp = text.codePointAt(text.offsetByCodePoints(0, i));
                if ((i & 1) == 0 && !Character.isWhitespace(cp) && ".,!?;:()[]{}\"'".indexOf(cp) < 0) {
                    lastBlip = now;
                    return true;
                }
            }
            return false;
        }
    }
    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            if (!Companion.negotiated() || context.client().level == null) return;
            resetWorld(context.client());
            try {
                var data = JsonParser.parseString(new String(packet.bytes(), StandardCharsets.UTF_8)).getAsJsonObject();
                int entity = data.get("entity").getAsInt();
                String key = data.get("key").getAsString(), name = data.get("name").getAsString(), sound = data.get("sound").getAsString();
                int ttl = data.get("ttl").getAsInt();
                if (ttl <= 0 || key.isEmpty()) { LINES.remove(entity); return; }
                if (ttl > 1800 || key.length() > 256 || name.length() > 256 || sound.length() > 256) return;
                var old = LINES.get(entity);
                var line = old != null && old.key.equals(key) && old.name.equals(name) && old.sound.equals(sound)
                        ? old : new Line(key, name, sound);
                line.until = context.client().level.getGameTime() + ttl;
                LINES.put(entity, line);
            } catch (RuntimeException ignored) {}
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            resetWorld(client);
            if (client.level != null) LINES.values().removeIf(line -> line.until <= client.level.getGameTime());
        });
        ClientEntityEvents.ENTITY_UNLOAD.register((entity, world) -> {
            LINES.remove(entity.getId());
            REVEALS.remove(entity);
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> {
            LINES.clear();
            REVEALS.clear();
        });
    }
    private static void resetWorld(Minecraft client) {
        if (level != client.level) { level = client.level; LINES.clear(); REVEALS.clear(); }
    }
    public static Component visible(Entity entity, double distanceSq) {
        if (distanceSq > 256 || !Companion.negotiated()) return null;
        var line = LINES.get(entity.getId());
        if (line == null) return null;
        String text = Component.translatable(line.key).getString().replace("{name}", line.name);
        long now = System.nanoTime();
        var reveal = REVEALS.get(entity);
        if (reveal == null || !reveal.text.equals(text)) {
            reveal = new Reveal(text, now);
            REVEALS.put(entity, reveal);
        }
        int count = reveal.visibleCount(now);
        if (count <= 0) return null;
        if (reveal.nextBlip(count, now) && !line.sound.isEmpty()) {
            var sound = Identifier.tryParse(line.sound);
            if (sound != null) Minecraft.getInstance().getSoundManager().play(
                    SimpleSoundInstance.forUI(Holder.direct(SoundEvent.createVariableRangeEvent(sound)),
                            (float) ThreadLocalRandom.current().nextDouble(0.94, 1.07), 0.42f));
        }
        return Component.literal(text.substring(0, text.offsetByCodePoints(0, count)));
    }
    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "entity_chatter"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > 4096) { buf.skipBytes(buf.readableBytes()); return new Packet(new byte[0]); }
                    byte[] bytes = new byte[buf.readableBytes()]; buf.readBytes(bytes); return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
