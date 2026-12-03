package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.particle.SingleQuadParticle;
import net.minecraft.client.renderer.state.level.QuadParticleRenderState;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.data.AtlasIds;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;
import org.joml.Quaternionf;

/** Pack-defined animated particles without changing the vanilla particle registry. */
final class CustomParticles {
    private CustomParticles() {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            if (!Companion.negotiated() || client.level == null) return;
            try {
                var data = JsonParser.parseString(new String(packet.bytes(), StandardCharsets.UTF_8)).getAsJsonObject();
                var id = Identifier.parse(data.get("particle").getAsString());
                var origin = vector(data.get("position"));
                var spread = vector(data.get("spread"));
                float speed = data.get("speed").getAsFloat();
                int count = data.get("count").getAsInt();
                if (origin == null || spread == null || !Float.isFinite(speed) || count < 0 || count > 4096) return;
                var profile = profile(client, id);
                if (profile == null) return;
                var random = client.level.getRandom();
                if (count == 0) {
                    client.particleEngine.add(new Animated(client.level, origin, spread.scale(speed), profile));
                } else {
                    for (int i = 0; i < count; i++) {
                        var at = origin.add(random.nextGaussian() * spread.x, random.nextGaussian() * spread.y,
                                random.nextGaussian() * spread.z);
                        var velocity = new Vec3(random.nextGaussian() * speed, random.nextGaussian() * speed,
                                random.nextGaussian() * speed);
                        if (at.isFinite() && velocity.isFinite()) {
                            client.particleEngine.add(new Animated(client.level, at, velocity, profile));
                        }
                    }
                }
            } catch (IOException | RuntimeException ignored) {}
        });
    }

    private static Vec3 vector(JsonElement value) {
        var array = value.getAsJsonArray();
        if (array.size() != 3) return null;
        var result = new Vec3(array.get(0).getAsDouble(), array.get(1).getAsDouble(), array.get(2).getAsDouble());
        return result.isFinite() ? result : null;
    }

    private record Profile(List<TextureAtlasSprite> frames, int lifetime, float startSize, float endSize,
                           boolean flat, float fadeIn, float fadeOut) {}

    private static Profile profile(Minecraft client, Identifier id) throws IOException {
        var resources = client.getResourceManager();
        var catalog = resources.getResource(Identifier.fromNamespaceAndPath(id.getNamespace(), "moddedmc/particles.json"));
        var definition = resources.getResource(Identifier.fromNamespaceAndPath(id.getNamespace(), "particles/" + id.getPath() + ".json"));
        if (catalog.isEmpty() || definition.isEmpty()) return null;
        var entry = JsonParser.parseString(catalog.get().readAllAsString()).getAsJsonObject().getAsJsonObject(id.getPath());
        if (entry == null) return null;
        int lifetime = entry.get("lifetime").getAsInt();
        float startSize = entry.get("start_size").getAsFloat(), endSize = entry.get("end_size").getAsFloat();
        float fadeIn = entry.get("fade_in_ticks").getAsFloat(), fadeOut = entry.get("fade_out_fraction").getAsFloat();
        boolean flat = entry.get("flat").getAsBoolean();
        if (lifetime < 1 || lifetime > 1200 || !Float.isFinite(startSize) || !Float.isFinite(endSize)
                || startSize <= 0 || endSize <= 0 || Math.max(startSize, endSize) > 64
                || !Float.isFinite(fadeIn) || fadeIn <= 0 || !Float.isFinite(fadeOut) || fadeOut <= 0 || fadeOut > 1) return null;
        var textures = JsonParser.parseString(definition.get().readAllAsString()).getAsJsonObject().getAsJsonArray("textures");
        if (textures.isEmpty() || textures.size() > 256) return null;
        var atlas = client.getAtlasManager().getAtlasOrThrow(AtlasIds.PARTICLES);
        var sprites = new ArrayList<TextureAtlasSprite>();
        for (var texture : textures) {
            var sprite = atlas.getSprite(Identifier.parse(texture.getAsString()));
            if (sprite == atlas.missingSprite()) return null;
            sprites.add(sprite);
        }
        return new Profile(List.copyOf(sprites), lifetime, startSize, endSize, flat, fadeIn, fadeOut);
    }

    private static final class Animated extends SingleQuadParticle {
        private final Profile profile;
        private final float angle;

        Animated(ClientLevel level, Vec3 at, Vec3 velocity, Profile profile) {
            super(level, at.x, at.y, at.z, profile.frames.getFirst());
            this.profile = profile;
            lifetime = profile.lifetime;
            hasPhysics = false;
            setParticleSpeed(velocity.x, velocity.y, velocity.z);
            angle = random.nextFloat() * (float) (Math.PI * 2);
            double radius = Math.max(profile.startSize, profile.endSize) * 1.5;
            double height = profile.flat ? 1 : radius;
            setBoundingBox(new AABB(x - radius, y - height, z - radius, x + radius, y + height, z + radius));
        }

        @Override public void tick() {
            xo = x; yo = y; zo = z;
            x += xd; y += yd; z += zd;
            setBoundingBox(getBoundingBox().move(xd, yd, zd));
            if (++age >= lifetime) remove();
        }

        @Override public void extract(QuadParticleRenderState state, Camera camera, float partial) {
            float time = age + partial;
            float progress = Math.clamp(time / lifetime, 0, 1);
            int index = Math.min(profile.frames.size() - 1, (int) (progress * profile.frames.size()));
            setSprite(profile.frames.get(index));
            float fade = Math.clamp((1 - progress) / profile.fadeOut, 0, 1);
            setAlpha(Math.min(1, time / profile.fadeIn) * fade * fade * (3 - 2 * fade));
            quadSize = profile.startSize + (profile.endSize - profile.startSize) * (1 - (1 - progress) * (1 - progress));
            if (profile.flat) {
                extractRotatedQuad(state, camera, new Quaternionf().rotationY(angle).rotateX(-(float) Math.PI / 2), partial);
            } else {
                super.extract(state, camera, partial);
            }
        }

        @Override protected Layer getLayer() { return Layer.TRANSLUCENT; }
        @Override protected int getLightCoords(float partial) { return 0xF000F0; }
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "custom_particles"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > 2048) { buf.skipBytes(buf.readableBytes()); return new Packet(new byte[0]); }
                    byte[] bytes = new byte[buf.readableBytes()]; buf.readBytes(bytes); return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
