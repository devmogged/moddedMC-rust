package dev.moddedmc.companion.rig;

import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.PlayerActions;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.UUID;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.Vec3;

/** A short camera pose bound to the current mount and a server-advertised action. */
public final class MountedView {
    private static final int HEADER = 46, MAX_ACTION = 128;
    private static Lease active, offer;
    private static int remaining, offerRemaining;
    private static double mouseX, mouseY;
    private static int wheel;

    private MountedView() {}

    record Lease(int id, UUID uuid, Vec3 offset, float yaw, float pitch, float forward, String action,
                 boolean pointer, boolean admission) {
        static Lease read(byte[] bytes) {
            if (bytes.length < HEADER || bytes.length > HEADER + MAX_ACTION
                    || bytes[0] < 1 || bytes[0] > 3) return null;
            var buf = ByteBuffer.wrap(bytes).position(1);
            int id = buf.getInt();
            var uuid = new UUID(buf.getLong(), buf.getLong());
            float x = buf.getFloat(), y = buf.getFloat(), z = buf.getFloat();
            float yaw = buf.getFloat(), pitch = buf.getFloat(), forward = buf.getFloat();
            if (!(Math.abs(x) <= 32 && Math.abs(y) <= 32 && Math.abs(z) <= 32
                    && Math.abs(yaw) <= 180 && Math.abs(pitch) <= 90 && Math.abs(forward) <= 8)) return null;
            int length = Byte.toUnsignedInt(buf.get());
            if (length == 0 || length != buf.remaining()) return null;
            String action = new String(bytes, HEADER, length, StandardCharsets.US_ASCII);
            if (action.indexOf(':') <= 0 || Identifier.tryParse(action) == null) return null;
            return new Lease(id, uuid, new Vec3(x, y, z), yaw, pitch, forward, action,
                    bytes[0] == 2, bytes[0] == 3);
        }

        boolean matches(Entity mount) {
            return mount != null && !mount.isRemoved() && mount.getId() == id && mount.getUUID().equals(uuid);
        }
    }

    public record Frame(Vec3 position, float yaw, float pitch) {}

    public static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            if (!Companion.negotiated() || client.player == null) return;
            var incoming = Lease.read(packet.bytes);
            if (incoming == null || !incoming.matches(client.player.getVehicle())) return;
            if (incoming.admission) {
                if (PlayerActions.isMountedUse(incoming.action)) {
                    offer = incoming;
                    offerRemaining = 6;
                }
                return;
            }
            if (PlayerActions.holding(client, incoming.action)) {
                if (active == null || !active.uuid.equals(incoming.uuid)
                        || !active.action.equals(incoming.action)) clearPointer();
                active = incoming;
                remaining = 12;
            }
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            if (active != null && (--remaining <= 0 || client.player == null
                    || !active.matches(client.player.getVehicle())
                    || !PlayerActions.holding(client, active.action))) active = null;
            if (offer != null && (--offerRemaining <= 0 || client.player == null
                    || !offer.matches(client.player.getVehicle()))) offer = null;
            var mount = pointerMount(client);
            if (mount != null && (mouseX != 0 || mouseY != 0 || wheel != 0)) {
                PlayerActions.sendMountedPointer(client, mount, (float) mouseX, (float) mouseY, wheel);
            }
            clearPointer();
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> {
            active = null;
            offer = null;
            clearPointer();
        });
    }

    private static void clearPointer() {
        mouseX = mouseY = 0;
        wheel = 0;
    }

    private static Entity pointerMount(Minecraft client) {
        if (active == null || !active.pointer || !Companion.negotiated() || client.player == null
                || client.gui.screen() != null || client.gui.overlay() != null
                || !PlayerActions.holding(client, active.action)) return null;
        var vehicle = client.player.getVehicle();
        return active.matches(vehicle) ? vehicle : null;
    }

    public static String offeredUse(Minecraft client) {
        if (offer != null && client.player != null && offer.matches(client.player.getVehicle())) {
            return offer.action;
        }
        return pointerMount(client) != null && PlayerActions.isMountedUse(active.action) ? active.action : null;
    }

    public static boolean mouse(double x, double y) {
        if (pointerMount(Minecraft.getInstance()) == null || !Double.isFinite(x) || !Double.isFinite(y))
            return false;
        mouseX = Math.clamp(mouseX + x, -1024.0, 1024.0);
        mouseY = Math.clamp(mouseY + y, -1024.0, 1024.0);
        return true;
    }

    public static boolean scroll(double delta) {
        var client = Minecraft.getInstance();
        if (pointerMount(client) == null || !Double.isFinite(delta) || delta == 0
                || !dev.moddedmc.companion.MountChoices.scrollAllowed(client)) return false;
        wheel = delta > 0 ? 1 : -1;
        return true;
    }

    public static Frame sample(Entity rider, float partial) {
        if (active == null || rider == null) return null;
        var client = Minecraft.getInstance();
        var mount = rider.getVehicle();
        if (rider != client.player || client.level == null || !active.matches(mount)
                || !PlayerActions.holding(client, active.action)) return null;
        float mountYaw = mount.getViewYRot(partial);
        float yaw = mountYaw + active.yaw;
        var anchor = mount.getPosition(partial).add(active.offset.yRot((float) Math.toRadians(-mountYaw)));
        var direction = Vec3.directionFromRotation(active.pitch, yaw);
        var desired = anchor.add(direction.scale(active.forward));
        var clip = client.level.clip(new ClipContext(anchor, desired, ClipContext.Block.VISUAL,
                ClipContext.Fluid.NONE, rider));
        return new Frame(clip.getLocation(), yaw, active.pitch);
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "mounted_view"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > HEADER + MAX_ACTION) {
                        buf.skipBytes(buf.readableBytes());
                        return new Packet(new byte[0]);
                    }
                    var bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
