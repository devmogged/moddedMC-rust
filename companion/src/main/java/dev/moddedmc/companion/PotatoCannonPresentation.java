package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Mth;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.item.ItemStack;

public final class PotatoCannonPresentation {
    private static final Identifier CANNON = Identifier.fromNamespaceAndPath("create", "potato_cannon");
    private static final String SHOT = "create:potato_cannon_shot";
    private static final Recoil MAIN = new Recoil();
    private static final Recoil OFF = new Recoil();

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var player = context.client().player;
            if (!Companion.negotiated() || player == null || !SHOT.equals(packet.animation)) return;
            if (matches(player.getItemInHand(packet.hand))) recoil(packet.hand).current = 0.2f;
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            MAIN.tick();
            OFF.tick();
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> {
            MAIN.clear();
            OFF.clear();
        });
    }

    public static boolean matches(ItemStack stack) {
        return CANNON.equals(stack.get(DataComponents.ITEM_MODEL));
    }

    public static float recoil(InteractionHand hand, float partial) {
        Recoil recoil = recoil(hand);
        return Mth.lerp(partial, recoil.previous, recoil.current);
    }

    private static Recoil recoil(InteractionHand hand) {
        return hand == InteractionHand.MAIN_HAND ? MAIN : OFF;
    }

    private static final class Recoil {
        private float previous;
        private float current;

        private void tick() {
            previous = current;
            current *= 0.8f;
        }

        private void clear() {
            previous = current = 0;
        }
    }

    private record Packet(InteractionHand hand, String animation) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "held_item_animation"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> {
                    buf.writeBoolean(packet.hand == InteractionHand.MAIN_HAND);
                    buf.writeCharSequence(packet.animation, StandardCharsets.US_ASCII);
                }, buf -> {
                    int size = buf.readableBytes();
                    if (size < 2 || size > 257) {
                        buf.skipBytes(size);
                        return new Packet(InteractionHand.MAIN_HAND, "");
                    }
                    int hand = buf.readUnsignedByte();
                    String animation = buf.readCharSequence(size - 1, StandardCharsets.US_ASCII).toString();
                    return new Packet(hand == 1 ? InteractionHand.MAIN_HAND : InteractionHand.OFF_HAND,
                            hand <= 1 ? animation : "");
                });

        @Override public Type<Packet> type() { return TYPE; }
    }
}
