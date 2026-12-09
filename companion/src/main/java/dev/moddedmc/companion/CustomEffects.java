package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.renderer.RenderPipelines;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.network.chat.Component;

/** Renders server-registered status effects without assigning them vanilla registry IDs. */
public final class CustomEffects {
    private static final Map<Identifier, Projection> ACTIVE = new HashMap<>();
    private static boolean naturalRegeneration = true;

    private CustomEffects() {}

    static void register() {
        CustomEffectHeartOverlays.register();
        TrackedCustomEffects.register();
        CustomEffectGlows.register();
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        PayloadTypeRegistry.serverboundPlay().register(Request.TYPE, Request.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            if (!Companion.customEffectsNegotiated() || context.client().level == null) return;
            apply(packet.bytes(), context.client().level.getGameTime());
        });
    }

    static void request() {
        var client = Minecraft.getInstance();
        if (!Companion.customEffectsNegotiated() || client.getConnection() == null) return;
        client.getConnection().send(new ServerboundCustomPayloadPacket(new Request(new byte[] {1, 0})));
        client.getConnection().send(new ServerboundCustomPayloadPacket(new Request(new byte[] {1, 1})));
    }

    static void apply(byte[] bytes, long now) {
        if (bytes.length > 16384) return;
        try {
            var root = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
            if (root.get("version").getAsInt() != 1) return;
            var next = new HashMap<Identifier, Projection>();
            for (var item : root.getAsJsonArray("effects")) {
                var value = item.getAsJsonObject();
                var id = Identifier.tryParse(value.get("id").getAsString());
                int duration = value.get("duration").getAsInt();
                int amplifier = value.get("amplifier").getAsInt();
                if (id == null || duration < -1 || amplifier < 0 || amplifier > 255) return;
                next.put(id, new Projection(id, duration, amplifier,
                        value.get("ambient").getAsBoolean(), value.get("particles").getAsBoolean(),
                        value.get("icon").getAsBoolean(), value.has("allowsFullHungerFood")
                                && value.get("allowsFullHungerFood").getAsBoolean(),
                        duration < 0 ? Long.MAX_VALUE : now + duration));
            }
            boolean regeneration = !root.has("naturalRegeneration") || root.get("naturalRegeneration").getAsBoolean();
            synchronized (ACTIVE) {
                ACTIVE.clear();
                ACTIVE.putAll(next);
                naturalRegeneration = regeneration;
            }
        } catch (RuntimeException ignored) {}
    }

    static List<Projection> active(long now) {
        synchronized (ACTIVE) {
            ACTIVE.values().removeIf(effect -> effect.expiresAt() <= now);
            return ACTIVE.values().stream()
                    .sorted(Comparator.comparing(effect -> effect.id().toString()))
                    .map(effect -> effect.duration() < 0 ? effect : new Projection(effect.id(),
                            (int) Math.max(0, effect.expiresAt() - now), effect.amplifier(), effect.ambient(),
                            effect.particles(), effect.icon(), effect.allowsFullHungerFood(), effect.expiresAt()))
                    .toList();
        }
    }

    public static boolean allowsFullHungerFood(long now) {
        if (!Companion.customEffectsNegotiated()) return false;
        synchronized (ACTIVE) {
            return ACTIVE.values().stream().anyMatch(effect ->
                    effect.allowsFullHungerFood() && effect.expiresAt() > now);
        }
    }

    public static boolean isActive(Identifier id, long now) {
        synchronized (ACTIVE) {
            var effect = ACTIVE.get(id);
            return effect != null && effect.expiresAt() > now;
        }
    }

    static int amplifier(Identifier id, long now) {
        synchronized (ACTIVE) {
            var effect = ACTIVE.get(id);
            return effect != null && effect.expiresAt() > now ? effect.amplifier() : -1;
        }
    }

    public static boolean naturalRegeneration() {
        synchronized (ACTIVE) { return naturalRegeneration; }
    }

    static void clear() {
        synchronized (ACTIVE) {
            ACTIVE.clear();
            naturalRegeneration = true;
        }
        TrackedCustomEffects.clear();
    }

    public static void drawHud(GuiGraphicsExtractor graphics) {
        var client = Minecraft.getInstance();
        if (!Companion.customEffectsNegotiated() || client.player == null || client.level == null) return;
        var effects = active(client.level.getGameTime()).stream().filter(Projection::icon).toList();
        int x = client.getWindow().getGuiScaledWidth() - 25;
        int y = 5 + client.player.getActiveEffects().size() * 26;
        for (var effect : effects) {
            graphics.blit(RenderPipelines.GUI_TEXTURED, effect.texture(), x, y, 0, 0, 18, 18, 18, 18, 0xffffffff);
            y += 26;
        }
    }

    public static void drawInventory(GuiGraphicsExtractor graphics, int mx, int my, int x, int y) {
        var client = Minecraft.getInstance();
        if (!Companion.customEffectsNegotiated() || client.level == null) return;
        for (var effect : active(client.level.getGameTime()).stream().filter(Projection::icon).toList()) {
            graphics.blit(RenderPipelines.GUI_TEXTURED, effect.texture(), x, y, 0, 0, 18, 18, 18, 18, 0xffffffff);
            if (mx >= x && mx < x + 18 && my >= y && my < y + 18) {
                var name = Component.translatable(effect.translationKey());
                if (effect.amplifier() > 0) name = Component.translatable("potion.withAmplifier", name,
                        Component.translatable("potion.potency." + effect.amplifier()));
                var lines = new ArrayList<Component>();
                lines.add(name);
                if (effect.duration() > 0) lines.add(Component.literal(formatDuration(effect.duration())));
                graphics.setComponentTooltipForNextFrame(client.font, lines, mx, my);
            }
            y += 22;
        }
    }

    private static String formatDuration(int ticks) {
        int seconds = ticks / 20;
        return String.format(java.util.Locale.ROOT, "%d:%02d", seconds / 60, seconds % 60);
    }

    record Projection(Identifier id, int duration, int amplifier, boolean ambient, boolean particles,
                      boolean icon, boolean allowsFullHungerFood, long expiresAt) {
        Identifier texture() {
            return Identifier.fromNamespaceAndPath(id.getNamespace(), "textures/mob_effect/" + id.getPath() + ".png");
        }
        String translationKey() {
            return "effect." + id.getNamespace() + "." + id.getPath().replace('/', '.');
        }
    }

    private record Request(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Request> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "custom_effects"));
        private static final StreamCodec<FriendlyByteBuf, Request> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > 16) { buf.skipBytes(buf.readableBytes()); return new Request(new byte[0]); }
                    byte[] bytes = new byte[buf.readableBytes()]; buf.readBytes(bytes); return new Request(bytes);
                });
        @Override public Type<Request> type() { return TYPE; }
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "custom_effects"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > 16384) { buf.skipBytes(buf.readableBytes()); return new Packet(new byte[0]); }
                    byte[] bytes = new byte[buf.readableBytes()]; buf.readBytes(bytes); return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
