package dev.moddedmc.companion;

import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.particles.ParticleTypes;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.phys.Vec3;

final class EntityTeleport {
    private EntityTeleport() {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var level = context.client().level;
            if (!Companion.negotiated() || level == null || !packet.valid()) return;
            var vehicle = level.getEntity(packet.id);
            if (vehicle == null) return;

            var random = level.getRandom();
            for (int i = 0; i < packet.particles; ++i) {
                double progress = (double) i / Math.max(1, packet.particles - 1);
                var at = packet.origin.lerp(packet.destination, progress);
                level.addParticle(ParticleTypes.PORTAL,
                        at.x + (random.nextDouble() - 0.5) * packet.width * 2.0,
                        at.y + random.nextDouble() * packet.height,
                        at.z + (random.nextDouble() - 0.5) * packet.width * 2.0,
                        (random.nextDouble() - 0.5) * 0.2,
                        (random.nextDouble() - 0.5) * 0.2,
                        (random.nextDouble() - 0.5) * 0.2);
            }

            vehicle.getInterpolation().cancel();
            vehicle.snapTo(packet.destination, packet.yaw, packet.pitch);
            snapRig(level, vehicle);
            snapRiders(vehicle);
        });
    }

    private static void snapRig(ClientLevel level, Entity vehicle) {
        for (var entity : level.entitiesForRendering()) {
            if (!(entity instanceof ItemDisplay display) || display.itemRenderState() == null) continue;
            var data = display.itemRenderState().itemStack().get(DataComponents.CUSTOM_DATA);
            if (data == null || data.copyTag().getIntOr("moddedmc:rig_mount", -1) != vehicle.getId()) continue;
            display.getInterpolation().cancel();
            display.snapTo(vehicle.position());
        }
    }

    private static void snapRiders(Entity vehicle) {
        for (var rider : vehicle.getPassengers()) {
            rider.getInterpolation().cancel();
            vehicle.positionRider(rider);
            rider.setOldPosAndRot();
            snapRiders(rider);
        }
    }

    private record Packet(int id, Vec3 origin, Vec3 destination, float yaw, float pitch,
                          float width, float height, int particles) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "entity_teleport"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> {
                    buf.writeVarInt(packet.id);
                    writePosition(buf, packet.origin);
                    writePosition(buf, packet.destination);
                    buf.writeFloat(packet.yaw);
                    buf.writeFloat(packet.pitch);
                    buf.writeFloat(packet.width);
                    buf.writeFloat(packet.height);
                    buf.writeByte(packet.particles);
                },
                buf -> new Packet(buf.readVarInt(), readPosition(buf), readPosition(buf), buf.readFloat(),
                        buf.readFloat(), buf.readFloat(), buf.readFloat(), buf.readUnsignedByte()));

        private static void writePosition(FriendlyByteBuf buf, Vec3 position) {
            buf.writeDouble(position.x).writeDouble(position.y).writeDouble(position.z);
        }

        private static Vec3 readPosition(FriendlyByteBuf buf) {
            return new Vec3(buf.readDouble(), buf.readDouble(), buf.readDouble());
        }

        boolean valid() {
            return origin.isFinite() && destination.isFinite()
                    && Float.isFinite(yaw) && Float.isFinite(pitch)
                    && Float.isFinite(width) && width > 0 && Float.isFinite(height) && height > 0;
        }

        @Override public Type<Packet> type() { return TYPE; }
    }
}
