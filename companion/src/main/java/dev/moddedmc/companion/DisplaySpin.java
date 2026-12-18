package dev.moddedmc.companion;

import com.mojang.math.Transformation;
import java.nio.ByteBuffer;
import java.util.HashMap;
import java.util.Map;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.entity.state.DisplayEntityRenderState;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Display;
import org.joml.Quaternionf;
import org.joml.Quaternionfc;
import org.joml.Vector3f;
import org.joml.Vector3fc;

/**
 * Client-side continuous rigid-body rotation for spinning {@link Display} entities offloaded
 * over {@code moddedmc:display_spin} when {@link Protocol#COMPACT_ENTITY_ANIMATION} is active.
 */
public final class DisplaySpin {
    private static final int VERSION = 1;
    private static final int STOP_BYTES = 9;
    private static final int START_BYTES = 49;

    record Spin(
            float axisX, float axisY, float axisZ,
            float radPerTick,
            Quaternionf startQ,
            Vector3f startTrans,
            long startTick) {}

    private static final Map<Integer, Spin> SPINS = new HashMap<>();
    private static ClientLevel trackedLevel;

    private DisplaySpin() {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var level = context.client().level;
            if (!Companion.canUseCompactEntityAnimation() || level == null) {
                return;
            }
            if (trackedLevel != level) {
                SPINS.clear();
                trackedLevel = level;
            }
            applyPacket(SPINS, packet.bytes(), level.getGameTime());
        });
    }

    static void clear() {
        SPINS.clear();
        trackedLevel = null;
    }

    static void removeEntity(int entityId) {
        SPINS.remove(entityId);
    }

    static boolean applyPacket(Map<Integer, Spin> map, byte[] bytes, long gameTime) {
        if (bytes.length != STOP_BYTES && bytes.length != START_BYTES) {
            return false;
        }
        var buf = ByteBuffer.wrap(bytes);
        if (Byte.toUnsignedInt(buf.get()) != VERSION) {
            return false;
        }
        int entityId = buf.getInt();
        if (bytes.length == STOP_BYTES) {
            map.remove(entityId);
            return true;
        }
        float ax = buf.getFloat();
        float ay = buf.getFloat();
        float az = buf.getFloat();
        float rate = buf.getFloat();
        float qx = buf.getFloat();
        float qy = buf.getFloat();
        float qz = buf.getFloat();
        float qw = buf.getFloat();
        float tx = buf.getFloat();
        float ty = buf.getFloat();
        float tz = buf.getFloat();
        if (!Float.isFinite(ax) || !Float.isFinite(ay) || !Float.isFinite(az)
                || !Float.isFinite(rate) || !Float.isFinite(qx) || !Float.isFinite(qy)
                || !Float.isFinite(qz) || !Float.isFinite(qw) || !Float.isFinite(tx)
                || !Float.isFinite(ty) || !Float.isFinite(tz)) {
            return false;
        }
        if (rate == 0.0f) {
            map.remove(entityId);
            return true;
        }
        map.put(entityId, new Spin(
                ax, ay, az, rate,
                new Quaternionf(qx, qy, qz, qw).normalize(),
                new Vector3f(tx, ty, tz),
                gameTime));
        return true;
    }

    static Transformation evaluate(Spin spin, long gameTime, float partial, Vector3fc scale, Quaternionfc rightRot) {
        float elapsed = Math.max(0.0f, (gameTime - spin.startTick) + partial);
        var rot = new Quaternionf().fromAxisAngleRad(spin.axisX, spin.axisY, spin.axisZ, spin.radPerTick * elapsed);
        var trans = rot.transform(new Vector3f(spin.startTrans));
        var leftRot = new Quaternionf(rot).mul(spin.startQ);
        return new Transformation(trans, leftRot, new Vector3f(scale), new Quaternionf(rightRot));
    }

    public static void apply(Display entity, DisplayEntityRenderState state, float partial) {
        if (!Companion.canUseCompactEntityAnimation() || SPINS.isEmpty()) {
            return;
        }
        var previous = state.renderState;
        if (previous == null) {
            return;
        }
        var spin = SPINS.get(entity.getId());
        if (spin == null) {
            return;
        }
        var pose = previous.transformation().get(state.interpolationProgress);
        var result = evaluate(spin, entity.level().getGameTime(), partial, pose.scale(), pose.rightRotation());
        state.renderState = new Display.RenderState(
                ignored -> result,
                previous.billboardConstraints(),
                previous.brightnessOverride(),
                previous.shadowRadius(),
                previous.shadowStrength(),
                previous.glowColorOverride());
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "display_spin"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    byte[] bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });

        @Override
        public Type<Packet> type() {
            return TYPE;
        }
    }
}
