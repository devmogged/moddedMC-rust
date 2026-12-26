package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.particle.SingleQuadParticle;
import net.minecraft.client.renderer.state.level.QuadParticleRenderState;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.core.BlockPos;
import net.minecraft.core.SectionPos;
import net.minecraft.data.AtlasIds;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;
import org.joml.Quaternionf;

/** Pack-defined animated particles without changing the vanilla particle registry. */
final class CustomParticles {
    private static final Map<Identifier, Profile> PROFILES = new HashMap<>();
    private CustomParticles() {}

    static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.fromNamespaceAndPath("moddedmc", "custom_particles"),
                (ResourceManagerReloadListener) resources -> PROFILES.clear());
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
                if (profile == null || profile.attraction != null) return;
                var random = client.level.getRandom();
                if (profile.travel != null) {
                    double distance = spread.length();
                    if (count == 0 && distance > 0 && distance <= 32 && speed > 0 && speed <= 4
                            && distance >= speed) {
                        client.particleEngine.add(new Animated(client.level, origin, spread, profile, 1, speed));
                    }
                } else if (count == 0) {
                    client.particleEngine.add(new Animated(client.level, origin, spread.scale(speed), profile));
                } else {
                    for (int i = 0; i < count; i++) {
                        var at = origin.add(random.nextGaussian() * spread.x, random.nextGaussian() * spread.y,
                                random.nextGaussian() * spread.z);
                        var velocity = profile.burst == null
                                ? new Vec3(random.nextGaussian() * speed, random.nextGaussian() * speed,
                                        random.nextGaussian() * speed)
                                : profile.burst.velocity(random.nextDouble(), random.nextDouble(), random.nextDouble());
                        if (at.isFinite() && velocity.isFinite()) {
                            client.particleEngine.add(new Animated(client.level, at, velocity, profile));
                        }
                    }
                }
            } catch (IOException | RuntimeException ignored) {}
        });
        DisplayParticleTrails.register();
    }

    static void emitLocal(Minecraft client, Identifier id, Vec3 at, Vec3 velocity, float size) {
        if (client.level == null || !at.isFinite() || !velocity.isFinite()) return;
        try {
            var profile = profile(client, id);
            if (profile != null && profile.attraction == null && profile.travel == null)
                client.particleEngine.add(new Animated(client.level, at, velocity, profile, size));
        } catch (IOException | RuntimeException ignored) {}
    }

    static void emitTracked(Minecraft client, Identifier id, net.minecraft.world.entity.Entity entity,
                            int count, float width) {
        if (client.level == null || client.level.getEntity(entity.getId()) != entity
                || entity.isRemoved() || count < 1 || count > 32 || !Float.isFinite(width) || width <= 0 || width > 32)
            return;
        try {
            var profile = profile(client, id);
            if (profile == null || profile.attraction == null) return;
            var origin = entity.position();
            if (!origin.isFinite()) return;
            var random = client.level.getRandom();
            for (int i = 0; i < count; i++) {
                var at = origin.add((random.nextDouble() - .5) * width, (random.nextDouble() - .5) * width,
                        (random.nextDouble() - .5) * width);
                client.particleEngine.add(new TrackedParticle(client.level, at, profile, entity));
            }
        } catch (IOException | RuntimeException ignored) {}
    }

    private static Vec3 vector(JsonElement value) {
        var array = value.getAsJsonArray();
        if (array.size() != 3) return null;
        var result = new Vec3(array.get(0).getAsDouble(), array.get(1).getAsDouble(), array.get(2).getAsDouble());
        return result.isFinite() ? result : null;
    }

    private record Profile(Identifier id, List<TextureAtlasSprite> frames, int lifetime, float startSize, float endSize,
                           boolean flat, float fadeIn, float fadeOut, int radialQuads, RisingSmoke smoke,
                           Burst burst, Trail trail, boolean alignMotion, Spin spin, int verticalFrames, DriftingPuff puff, Wave wave, EntityAttraction attraction,
                           float uprightBounds, Travel travel) {}

    /** An authored path: directional packet spread is displacement, not velocity. */
    private record Travel(double exponent, float alpha, double radius, int twirls) {
        static Travel read(com.google.gson.JsonObject json) {
            var travel = new Travel(json.get("exponent").getAsDouble(), json.get("alpha").getAsFloat(),
                    json.get("twirl_radius").getAsDouble(), json.get("twirls").getAsBigDecimal().intValueExact());
            if (!Double.isFinite(travel.exponent) || travel.exponent <= 0 || travel.exponent > 4
                    || !unit(travel.alpha) || !unit(travel.radius) || travel.twirls < 0 || travel.twirls > 8)
                throw new IllegalArgumentException("Invalid particle travel");
            return travel;
        }
    }

    private record Flight(Vec3 origin, Vec3 displacement, double radius, double phase, boolean aroundX) {
        Vec3 sample(double progress, int twirls) {
            double angle = phase + progress * twirls * Math.PI * 2;
            double transverse = radius * Math.sin(angle);
            return origin.add(displacement.scale(progress))
                    .add(aroundX ? 0 : transverse, radius * Math.cos(angle), aroundX ? transverse : 0);
        }
    }

    record Wave(float acceleration, float accelerationDecay, float dragGrowth, int collideAfter,
                int fadeColor, float colorRate) {
        static Wave read(com.google.gson.JsonObject json, int lifetime) {
            var wave = new Wave(json.get("acceleration").getAsFloat(), json.get("acceleration_decay").getAsFloat(),
                    json.get("drag_growth").getAsFloat(), json.get("collide_after").getAsInt(),
                    json.get("fade_color").getAsInt(), json.get("color_rate").getAsFloat());
            if (!unit(wave.acceleration) || !unit(wave.accelerationDecay) || !unit(wave.dragGrowth)
                    || wave.collideAfter < 0 || wave.collideAfter > lifetime || wave.fadeColor < 0
                    || wave.fadeColor > 0xFFFFFF || !unit(wave.colorRate))
                throw new IllegalArgumentException("Invalid wave particle");
            return wave;
        }
    }

    private record Spin(int lifetimeChoices, float rollSpeed, float drag) {
        boolean valid(int lifetime) {
            return lifetimeChoices > 0 && lifetimeChoices <= 1200 && lifetime + lifetimeChoices <= 1201
                    && Float.isFinite(rollSpeed) && Math.abs(rollSpeed) <= 1
                    && Float.isFinite(drag) && drag >= 0 && drag <= 1;
        }
    }

    private static boolean unit(double value) {
        return value >= 0 && value <= 1;
    }

    record Trail(float ticksPerFrame, Vec3 color, float alpha, float friction,
                 float startScale, float growth, boolean quadraticFade,
                 List<Vec3> palette, boolean smoothFadeIn, boolean shrinkWithFade, boolean pulse) {
        Trail(float ticksPerFrame, Vec3 color, float alpha, float friction,
              float startScale, float growth, boolean quadraticFade) {
            this(ticksPerFrame, color, alpha, friction, startScale, growth, quadraticFade,
                    List.of(), false, false, false);
        }
        boolean valid() {
            return Float.isFinite(ticksPerFrame) && ticksPerFrame > 0
                    && color != null && unit(color.x) && unit(color.y) && unit(color.z)
                    && unit(alpha) && unit(friction)
                    && startScale > 0 && startScale <= 1 && unit(growth)
                    && palette.size() <= 32 && palette.stream().allMatch(c -> c != null && unit(c.x) && unit(c.y) && unit(c.z));
        }

        int frameAt(float time, int frames) {
            return Math.min(frames - 1, (int) (time / ticksPerFrame));
        }

        float alphaAt(float time, float progress, float fadeIn, float fadeOut) {
            float fade = Math.clamp((1 - progress) / fadeOut, 0, 1);
            if (quadraticFade) {
                return alpha * Math.min(1, time / fadeIn) * fade * fade;
            }
            float result = alpha * smooth(fade);
            if (smoothFadeIn) result *= smooth(Math.clamp(time / fadeIn, 0, 1));
            if (pulse) result *= .65f + .35f * (float)Math.sin(progress * Math.PI * 4);
            return result;
        }

        private static float smooth(float t) { return t * t * (3 - 2 * t); }

        Vec3 colorAt(float progress) {
            if (palette.isEmpty()) return color;
            if (palette.size() == 1 || progress <= 0) return palette.getFirst();
            if (progress >= 1) return palette.getLast();
            float position = Math.clamp(progress, 0, 1) * (palette.size() - 1);
            int index = Math.min(palette.size() - 2, (int)position);
            return palette.get(index).lerp(palette.get(index + 1), position - index);
        }
    }

    record Burst(int lifetimeVariation, Vec3 color, float alpha, float shrink, float friction,
                 double minSpeed, double maxSpeed, double minRise, double maxRise) {
        boolean valid(int lifetime) {
            return lifetimeVariation > 0 && lifetimeVariation <= 1200 - lifetime + 1
                    && color != null && unit(color.x) && unit(color.y) && unit(color.z)
                    && unit(alpha) && unit(shrink) && unit(friction)
                    && minSpeed >= 0 && maxSpeed >= minSpeed && maxSpeed <= 4
                    && unit(minRise) && unit(maxRise) && maxRise >= minRise;
        }

        Vec3 velocity(double turn, double elevation, double pace) {
            double angle = turn * Math.PI * 2;
            double y = minRise + elevation * (maxRise - minRise);
            double horizontal = Math.sqrt(1 - y * y);
            double speed = minSpeed + pace * (maxSpeed - minSpeed);
            return new Vec3(Math.cos(angle) * horizontal * speed, y * speed, Math.sin(angle) * horizontal * speed);
        }

        float alphaAt(float progress, float fadeOut) {
            float fade = Math.clamp((1 - progress) / fadeOut, 0, 1);
            return alpha * fade * fade * (3 - 2 * fade);
        }
    }

    /**
     * Optional tick-relative smoke motion. Keep the float arithmetic used by
     * providers that draw a signed sample independently for each horizontal axis
     * and decrement their current opacity, not the normalized age fraction.
     */
    record TickDrift(int fadeBeforeEnd, float alphaStep, float alphaFloor,
                     float horizontalDivisor, float launchRiseDivisor, float gravity, float collisionSize) {
        static TickDrift read(com.google.gson.JsonObject json) {
            return new TickDrift(json.get("fade_before_end_ticks").getAsBigDecimal().intValueExact(),
                    json.get("alpha_step").getAsFloat(), json.get("alpha_floor").getAsFloat(),
                    json.get("horizontal_jitter_divisor").getAsFloat(),
                    json.get("launch_rise_divisor").getAsFloat(), json.get("gravity").getAsFloat(),
                    json.get("collision_size").getAsFloat());
        }

        boolean valid(int minimumLifetime) {
            return fadeBeforeEnd > 0 && fadeBeforeEnd <= minimumLifetime
                    && unit(alphaStep) && alphaStep > 0 && unit(alphaFloor)
                    && Float.isFinite(horizontalDivisor) && horizontalDivisor >= 1
                    && Float.isFinite(launchRiseDivisor) && launchRiseDivisor >= 1
                    && unit(gravity) && unit(collisionSize) && collisionSize > 0;
        }

        boolean active(int age, int lifetime, float currentAlpha) {
            return age < lifetime && !(currentAlpha <= 0);
        }

        float nextAlpha(int age, int lifetime, float currentAlpha) {
            return age >= lifetime - fadeBeforeEnd && currentAlpha > alphaFloor
                    ? currentAlpha - alphaStep : currentAlpha;
        }

        double lateral(float sample, boolean positive) {
            return sample / horizontalDivisor * (positive ? 1.0f : -1.0f);
        }

        double launchRise(float sample) {
            return sample / launchRiseDivisor;
        }

        double beforeMoveRise(double velocity) {
            return velocity - gravity;
        }
    }

    record RisingSmoke(int lifetimeVariation, float fadeStart, float fadeEnd, float alpha, float growth,
                       float rollSpeed, float friction, double acceleration, double riseLimit,
                       double verticalFriction, double verticalBoost, float fadeInProgress, boolean randomSprite,
                       TickDrift drift) {
        RisingSmoke(int lifetimeVariation, float fadeStart, float fadeEnd, float alpha, float growth,
                    float rollSpeed, float friction, double acceleration, double riseLimit) {
            this(lifetimeVariation, fadeStart, fadeEnd, alpha, growth, rollSpeed, friction,
                    acceleration, riseLimit, 1, 0, 0, false, null);
        }

        RisingSmoke(int lifetimeVariation, float fadeStart, float fadeEnd, float alpha, float growth,
                    float rollSpeed, float friction, double acceleration, double riseLimit,
                    double verticalFriction, double verticalBoost, float fadeInProgress, boolean randomSprite) {
            this(lifetimeVariation, fadeStart, fadeEnd, alpha, growth, rollSpeed, friction,
                    acceleration, riseLimit, verticalFriction, verticalBoost, fadeInProgress, randomSprite, null);
        }

        static RisingSmoke read(com.google.gson.JsonObject motion) {
            return new RisingSmoke(motion.get("lifetime_variation").getAsInt(),
                    motion.get("fade_start_progress").getAsFloat(), motion.get("fade_end_progress").getAsFloat(),
                    motion.get("alpha").getAsFloat(), motion.get("growth").getAsFloat(),
                    motion.get("roll_speed").getAsFloat(), motion.get("horizontal_friction").getAsFloat(),
                    motion.get("rise_acceleration").getAsDouble(), motion.get("rise_limit").getAsDouble(),
                    motion.has("vertical_friction") ? motion.get("vertical_friction").getAsDouble() : 1,
                    motion.has("vertical_boost") ? motion.get("vertical_boost").getAsDouble() : 0,
                    motion.has("fade_in_progress") ? motion.get("fade_in_progress").getAsFloat() : 0,
                    motion.has("random_sprite") && motion.get("random_sprite").getAsBoolean(),
                    motion.has("tick_drift") ? TickDrift.read(motion.getAsJsonObject("tick_drift")) : null);
        }

        boolean valid(int baseLifetime) {
            return baseLifetime > 0 && baseLifetime <= 1200
                    && lifetimeVariation > 0 && lifetimeVariation <= 1200
                    && Float.isFinite(fadeStart) && Float.isFinite(fadeEnd)
                    && fadeStart >= 0 && fadeEnd > fadeStart
                    && (baseLifetime + lifetimeVariation - 1) * fadeEnd <= 1200
                    && Float.isFinite(alpha) && alpha >= 0 && alpha <= 1
                    && Float.isFinite(growth) && growth > 0 && growth <= 1.02
                    && Float.isFinite(rollSpeed) && Math.abs(rollSpeed) <= 1
                    && Float.isFinite(friction) && friction >= 0 && friction <= 1
                    && Double.isFinite(acceleration) && Math.abs(acceleration) <= 1
                    && Double.isFinite(riseLimit) && riseLimit >= 0 && riseLimit <= 1
                    && Double.isFinite(verticalFriction) && verticalFriction >= 0 && verticalFriction <= 1
                    && Double.isFinite(verticalBoost) && Math.abs(verticalBoost) <= 1
                    && Float.isFinite(fadeInProgress) && fadeInProgress >= 0 && fadeInProgress <= fadeStart
                    && (drift == null || (baseLifetime + lifetimeVariation - 1 <= 1200
                            && fadeInProgress == 0 && drift.valid(baseLifetime)));
        }
        int totalLifetime(int baseLifetime) {
            return drift == null ? (int) Math.ceil(baseLifetime * fadeEnd) : baseLifetime;
        }

        float initialAlpha(int baseLifetime) {
            return drift == null ? alphaAt(0, baseLifetime) : alpha;
        }

        double nextRise(double current) {
            return Math.min(riseLimit, current * verticalFriction + acceleration);
        }

        float alphaAt(int age, int baseLifetime) {
            float progress = age / (float) baseLifetime;
            if (progress < fadeInProgress) return alpha * progress / fadeInProgress;
            return progress <= fadeStart ? alpha
                    : alpha * Math.max(0, 1 - (progress - fadeStart) / (fadeEnd - fadeStart));
        }
    }

    private static Profile profile(Minecraft client, Identifier id) throws IOException {
        var cached = PROFILES.get(id);
        if (cached != null) return cached;
        var resources = client.getResourceManager();
        var catalog = resources.getResource(Identifier.fromNamespaceAndPath(id.getNamespace(), "moddedmc/particles.json"));
        var definition = resources.getResource(Identifier.fromNamespaceAndPath(id.getNamespace(), "particles/" + id.getPath() + ".json"));
        if (catalog.isEmpty() || definition.isEmpty()) return null;
        var entry = JsonParser.parseString(catalog.get().readAllAsString()).getAsJsonObject().getAsJsonObject(id.getPath());
        if (entry == null) return null;
        int lifetime = entry.get("lifetime").getAsInt();
        float startSize = entry.get("start_size").getAsFloat(), endSize = entry.get("end_size").getAsFloat();
        Wave wave = entry.has("wave") ? Wave.read(entry.getAsJsonObject("wave"), lifetime) : null;
        boolean upright = entry.has("upright_bounds");
        float uprightBounds = upright ? entry.get("upright_bounds").getAsFloat() : 0;
        float fadeIn = wave == null && !upright ? entry.get("fade_in_ticks").getAsFloat() : 1;
        float fadeOut = upright ? 1 : entry.get("fade_out_fraction").getAsFloat();
        boolean flat = wave == null && !upright && entry.get("flat").getAsBoolean();
        boolean alignMotion = flat && entry.has("align_motion") && entry.get("align_motion").getAsBoolean();
        int radialQuads = entry.has("radial_quads") ? entry.get("radial_quads").getAsInt() : 0;
        RisingSmoke smoke = null;
        if (entry.has("rising_smoke")) {
            smoke = RisingSmoke.read(entry.getAsJsonObject("rising_smoke"));
            if (!smoke.valid(lifetime) || flat || radialQuads != 0 || endSize < startSize) return null;
        }
        Spin spin = null;
        if (entry.has("spinning")) {
            var motion = entry.getAsJsonObject("spinning");
            spin = new Spin(motion.get("lifetime_choices").getAsInt(),
                    motion.get("roll_speed").getAsFloat(), motion.get("drag").getAsFloat());
            if (!spin.valid(lifetime) || flat || radialQuads != 0 || smoke != null) return null;
        }
        if (lifetime < 1 || lifetime > 1200 || !Float.isFinite(startSize) || !Float.isFinite(endSize)
                || startSize <= 0 || endSize < 0 || (endSize == 0 && spin == null)
                || Math.max(startSize, endSize) > 64
                || !Float.isFinite(fadeIn) || fadeIn <= 0 || !Float.isFinite(fadeOut) || fadeOut <= 0 || fadeOut > 1
                || radialQuads < 0 || radialQuads > 8) return null;
        Burst burst = null;
        if (entry.has("upward_burst")) {
            var motion = entry.getAsJsonObject("upward_burst");
            burst = new Burst(motion.get("lifetime_variation").getAsInt(), vector(motion.get("color")),
                    motion.get("alpha").getAsFloat(), motion.get("shrink").getAsFloat(),
                    motion.get("friction").getAsFloat(), motion.get("min_speed").getAsDouble(),
                    motion.get("max_speed").getAsDouble(), motion.get("min_rise").getAsDouble(),
                    motion.get("max_rise").getAsDouble());
            if (!burst.valid(lifetime) || smoke != null || flat || radialQuads != 0 || endSize < startSize) return null;
        }
        Trail trail = null;
        if (entry.has("trail")) {
            var motion = entry.getAsJsonObject("trail");
            var palette = new ArrayList<Vec3>();
            if (motion.has("palette")) {
                for (var color : motion.getAsJsonArray("palette")) {
                    var parsed = vector(color);
                    if (parsed == null) return null;
                    palette.add(parsed);
                }
            }
            trail = new Trail(motion.get("ticks_per_frame").getAsFloat(), vector(motion.get("color")),
                    motion.get("alpha").getAsFloat(), motion.get("friction").getAsFloat(),
                    motion.has("start_scale") ? motion.get("start_scale").getAsFloat() : 1,
                    motion.has("growth") ? motion.get("growth").getAsFloat() : 0.35f,
                    motion.has("quadratic_fade") && motion.get("quadratic_fade").getAsBoolean(),
                    List.copyOf(palette),
                    motion.has("smooth_fade_in") && motion.get("smooth_fade_in").getAsBoolean(),
                    motion.has("shrink_with_fade") && motion.get("shrink_with_fade").getAsBoolean(),
                    motion.has("pulse") && motion.get("pulse").getAsBoolean());
            if (!trail.valid() || flat || radialQuads != 0 || smoke != null || burst != null || spin != null || endSize < startSize) {
                return null;
            }
        }
        DriftingPuff puff = null;
        if (entry.has("drifting_puff")) {
            if (flat || radialQuads != 0 || smoke != null || burst != null || trail != null || spin != null
                    || endSize < startSize || entry.has("vertical_strip")) return null;
            puff = DriftingPuff.read(entry.getAsJsonObject("drifting_puff"), lifetime);
        }
        if (wave != null && (radialQuads != 0 || smoke != null || burst != null || trail != null
                || spin != null || puff != null || entry.has("vertical_strip"))) return null;
        EntityAttraction attraction = null;
        if (entry.has("entity_attraction")) {
            if (wave != null || flat || radialQuads != 0 || smoke != null || burst != null || trail != null || spin != null
                    || puff != null || entry.has("vertical_strip")) return null;
            attraction = EntityAttraction.parse(entry.getAsJsonObject("entity_attraction"), lifetime, startSize, endSize);
        }
        if (upright && (!Float.isFinite(uprightBounds) || uprightBounds <= 0 || uprightBounds > 64
                || startSize != endSize || entry.has("flat") || radialQuads != 0 || wave != null || spin != null
                || puff != null || trail != null || smoke != null || burst != null || attraction != null
                || entry.has("vertical_strip"))) return null;
        Travel travel = null;
        if (entry.has("travel")) {
            if (flat || radialQuads != 0 || wave != null || spin != null || puff != null || trail != null
                    || smoke != null || burst != null || attraction != null || upright || entry.has("vertical_strip"))
                return null;
            travel = Travel.read(entry.getAsJsonObject("travel"));
        }
        var textures = JsonParser.parseString(definition.get().readAllAsString()).getAsJsonObject().getAsJsonArray("textures");
        if (textures.isEmpty() || textures.size() > 256) return null;
        var atlas = client.getAtlasManager().getAtlasOrThrow(AtlasIds.PARTICLES);
        var sprites = new ArrayList<TextureAtlasSprite>();
        for (var texture : textures) {
            var sprite = atlas.getSprite(Identifier.parse(texture.getAsString()));
            if (sprite == atlas.missingSprite()) return null;
            sprites.add(sprite);
        }
        int verticalFrames = 1;
        if (entry.has("vertical_strip") && entry.get("vertical_strip").getAsBoolean()) {
            if (sprites.size() != 1) return null;
            var contents = sprites.getFirst().contents();
            int width = contents.width(), height = contents.height();
            if (width < 2 || height % width != 0) return null;
            verticalFrames = height / width;
            if (verticalFrames < 2 || verticalFrames > 256) return null;
        }
        var profile = new Profile(id, List.copyOf(sprites), lifetime, startSize, endSize, flat, fadeIn,
                fadeOut, radialQuads, smoke, burst, trail, alignMotion, spin, verticalFrames, puff, wave, attraction,
                uprightBounds, travel);
        PROFILES.put(id, profile);
        return profile;
    }

    private static final class TrackedParticle extends SingleQuadParticle {
        private final Profile profile;
        private final java.lang.ref.WeakReference<net.minecraft.world.entity.Entity> carrier;

        TrackedParticle(ClientLevel level, Vec3 at, Profile profile, net.minecraft.world.entity.Entity entity) {
            super(level, at.x, at.y, at.z, profile.frames.getFirst());
            this.profile = profile;
            this.carrier = new java.lang.ref.WeakReference<>(entity);
            var motion = profile.attraction;
            lifetime = profile.lifetime + random.nextInt(motion.lifetimeVariation());
            var launch = motion.launch(random);
            setParticleSpeed(launch.x, launch.y, launch.z);
            quadSize = EntityAttraction.sample(profile.startSize, profile.endSize, random)
                    * EntityAttraction.sample(motion.minSize(), motion.maxSize(), random);
            var lo = motion.colorMin();
            var hi = motion.colorMax();
            setColor(EntityAttraction.sample((float) lo.x, (float) hi.x, random),
                    EntityAttraction.sample((float) lo.y, (float) hi.y, random),
                    EntityAttraction.sample((float) lo.z, (float) hi.z, random));
            setAlpha(EntityAttraction.sample(motion.alphaMin(), motion.alphaMax(), random));
            hasPhysics = motion.collision();
            setSize(.2f, .2f);
            setSprite(profile.frames.get(random.nextInt(profile.frames.size())));
        }

        public Identifier effectId() { return profile.id(); }
        public net.minecraft.world.entity.Entity target() { return carrier.get(); }

        @Override public void tick() {
            xo = x; yo = y; zo = z;
            if (age++ >= lifetime) { remove(); return; }
            var entity = target();
            var motion = profile.attraction;
            if (entity != null && !entity.isRemoved() && level.getEntity(entity.getId()) == entity) {
                var velocity = motion.steer(new Vec3(xd, yd, zd), new Vec3(x, y, z),
                        entity.getEyePosition(), entity.getDeltaMovement());
                xd = velocity.x; yd = velocity.y; zd = velocity.z;
            }
            move(xd, yd, zd);
            xd *= motion.drag(); yd *= motion.drag(); zd *= motion.drag();
        }

        @Override public float getQuadSize(float partial) {
            return quadSize * profile.attraction.growth(age + partial, lifetime);
        }

        @Override protected Layer getLayer() { return Layer.TRANSLUCENT; }
    }

    private static final class Animated extends SingleQuadParticle {
        private final Profile profile;
        private final float angle;
        private final Quaternionf radialRotation;
        private final BlockPos lightOrigin;
        private final int baseLifetime;
        private final float randomizedSize;
        private final double puffRise;
        private final Flight flight;

        public Identifier effectId() {
            return profile.id();
        }

        Animated(ClientLevel level, Vec3 at, Vec3 velocity, Profile profile) {
            this(level, at, velocity, profile, 1);
        }

        Animated(ClientLevel level, Vec3 at, Vec3 velocity, Profile profile, float size) {
            this(level, at, velocity, profile, size, 0);
        }

        Animated(ClientLevel level, Vec3 at, Vec3 velocity, Profile profile, float size, float travelSpeed) {
            super(level, at.x, at.y, at.z, profile.frames.getFirst());
            this.profile = profile;
            flight = profile.travel == null ? null
                    : new Flight(at, velocity, profile.travel.radius * random.nextDouble(),
                            Math.PI * 2 * random.nextDouble(), random.nextBoolean());
            int lifetimeVariation = profile.smoke != null ? profile.smoke.lifetimeVariation
                    : profile.burst != null ? profile.burst.lifetimeVariation
                    : profile.spin != null ? profile.spin.lifetimeChoices : 1;
            baseLifetime = flight != null ? Math.min(profile.lifetime, (int) (velocity.length() / travelSpeed))
                    : profile.puff != null ? profile.puff.lifetime(profile.lifetime, level.getRandom().nextFloat())
                    : profile.lifetime + (lifetimeVariation == 1 ? 0 : random.nextInt(lifetimeVariation));
            lifetime = profile.smoke == null ? baseLifetime : profile.smoke.totalLifetime(baseLifetime);
            hasPhysics = false;
            angle = profile.wave != null ? (float) Math.atan2(velocity.x, velocity.z)
                    : profile.alignMotion ? (float) Math.atan2(-velocity.z, velocity.x)
                    : random.nextFloat() * (float) (Math.PI * 2);
            if (profile.radialQuads > 0) {
                radialRotation = new Quaternionf().rotationY((float) (Math.atan2(velocity.x, velocity.z) - Math.PI))
                        .rotateX((float) (Math.atan2(velocity.y, Math.hypot(velocity.x, velocity.z)) - Math.PI / 2));
                lightOrigin = BlockPos.containing(at);
                // SingleQuadParticle centers every quad. Move that center half a quad out from the nozzle.
                var center = at.add(velocity.normalize().scale(profile.startSize));
                setPos(center.x, center.y, center.z);
                xo = x; yo = y; zo = z;
            } else {
                radialRotation = null;
                lightOrigin = null;
                var launch = profile.puff == null ? velocity : profile.puff.velocity(velocity, random);
                setParticleSpeed(launch.x, launch.y, launch.z);
            }
            if (profile.smoke != null) {
                quadSize = size * (profile.startSize + random.nextFloat() * (profile.endSize - profile.startSize));
                alpha = profile.smoke.initialAlpha(baseLifetime);
                roll = oRoll = profile.smoke.drift == null ? angle : 0;
                yd += profile.smoke.drift == null ? profile.smoke.verticalBoost
                        : profile.smoke.drift.launchRise(random.nextFloat());
                if (profile.smoke.randomSprite) setSprite(profile.frames.get(random.nextInt(profile.frames.size())));
            }
            randomizedSize = profile.puff != null ? size * profile.puff.size(profile.startSize, profile.endSize, random)
                    : profile.burst == null && profile.trail == null ? 0
                    : size * (profile.startSize + random.nextFloat() * (profile.endSize - profile.startSize));
            puffRise = profile.puff == null ? 0 : profile.puff.rise(level.getRandom().nextFloat());
            if (profile.puff != null) {
                var color = profile.puff.color(level.getRandom());
                setColor((float) color.x, (float) color.y, (float) color.z);
                setAlpha(1);
            }
            if (profile.trail != null) {
                var color = profile.trail.color;
                setColor((float) color.x, (float) color.y, (float) color.z);
            }
            if (profile.burst != null) {
                var color = profile.burst.color;
                setColor((float) color.x, (float) color.y, (float) color.z);
                setSprite(profile.frames.get(random.nextInt(profile.frames.size())));
            }
            if (flight != null) {
                setAlpha(profile.travel.alpha);
                quadSize = profile.startSize + random.nextFloat() * (profile.endSize - profile.startSize);
                setSize(.2f, .2f);
                setSprite(profile.frames.get((profile.frames.size() - 1) * 7 / 8));
                return;
            }
            if (profile.smoke != null && profile.smoke.drift != null) {
                hasPhysics = true;
                float width = profile.smoke.drift.collisionSize * size;
                setSize(width, width);
                return;
            }
            if (profile.uprightBounds > 0) {
                setSize(profile.uprightBounds * size, profile.uprightBounds * size);
                quadSize = profile.startSize * size;
                return;
            }
            if (profile.wave != null) {
                setSize(profile.startSize, profile.startSize);
                setParticleSpeed(0, 0, 0);
                return;
            }
            double radius = Math.max(profile.startSize, profile.endSize) * 1.5 * size;
            double height = profile.flat && radialRotation == null ? 1 : radius;
            setBoundingBox(new AABB(x - radius, y - height, z - radius, x + radius, y + height, z + radius));
        }

        @Override public void tick() {
            xo = x; yo = y; zo = z;
            if (flight != null) {
                if (age++ >= lifetime) { remove(); return; }
                double progress = Math.pow((double) age / lifetime, profile.travel.exponent);
                var point = flight.sample(progress, profile.travel.twirls);
                setSprite(profile.frames.get(age * (profile.frames.size() - 1) / lifetime));
                move(point.x - x, point.y - y, point.z - z);
                return;
            }
            if (profile.uprightBounds > 0) {
                // Legacy setSpriteFromAge runs before age increments, including the last tick.
                setSprite(profile.frames.get(age * (profile.frames.size() - 1) / lifetime));
                if (age++ >= lifetime) remove();
                return;
            }
            if (profile.wave != null) {
                var wave = profile.wave;
                float progress = (float) age / lifetime;
                setAlpha(Math.min(1, (1 - progress) / profile.fadeOut));
                rCol += (((wave.fadeColor >> 16) & 255) / 255f - rCol) * wave.colorRate;
                gCol += (((wave.fadeColor >> 8) & 255) / 255f - gCol) * wave.colorRate;
                bCol += ((wave.fadeColor & 255) / 255f - bCol) * wave.colorRate;
                float acceleration = wave.acceleration * (1 - wave.accelerationDecay * progress);
                xd += Math.sin(angle) * acceleration;
                zd += Math.cos(angle) * acceleration;
                hasPhysics = age > wave.collideAfter;
                if (age++ >= lifetime) { remove(); return; }
                move(xd, yd, zd);
                float friction = 1 - wave.dragGrowth * progress;
                xd *= friction;
                zd *= friction;
                return;
            }
            if (profile.puff != null) {
                if (age++ >= lifetime) { remove(); return; }
                yd += puffRise;
                x += xd; y += yd; z += zd;
                setBoundingBox(getBoundingBox().move(xd, yd, zd));
                if (y == yo) { xd *= 1.1; zd *= 1.1; }
                xd *= profile.puff.drag(); yd *= profile.puff.drag(); zd *= profile.puff.drag();
                return;
            }
            if (profile.smoke != null) {
                oRoll = roll;
                var drift = profile.smoke.drift;
                if (drift != null) {
                    if (!drift.active(age++, lifetime, alpha)) {
                        remove();
                        return;
                    }
                    quadSize *= profile.smoke.growth;
                    roll += profile.smoke.rollSpeed;
                    xd += drift.lateral(random.nextFloat(), random.nextBoolean());
                    zd += drift.lateral(random.nextFloat(), random.nextBoolean());
                    yd = drift.beforeMoveRise(yd);
                    move(xd, yd, zd);
                    alpha = drift.nextAlpha(age, lifetime, alpha);
                    return;
                }
                if (age++ >= lifetime) {
                    remove();
                    return;
                }
                quadSize *= profile.smoke.growth;
                roll += profile.smoke.rollSpeed;
                setAlpha(profile.smoke.alphaAt(age, baseLifetime));
                move(xd, yd, zd);
                xd *= profile.smoke.friction;
                zd *= profile.smoke.friction;
                yd = profile.smoke.nextRise(yd);
                return;
            }
            x += xd; y += yd; z += zd;
            setBoundingBox(getBoundingBox().move(xd, yd, zd));
            float friction = profile.trail != null ? profile.trail.friction
                    : profile.burst != null ? profile.burst.friction : 1;
            xd *= friction;
            yd *= friction;
            zd *= friction;
            if (profile.spin != null) {
                oRoll = roll;
                roll += profile.spin.rollSpeed;
                xd *= profile.spin.drag;
                yd *= profile.spin.drag;
                zd *= profile.spin.drag;
            }
            if (++age >= lifetime) remove();
        }

        @Override protected float getV0() {
            return profile.verticalFrames == 1 ? super.getV0() : stripV(0);
        }

        @Override protected float getV1() {
            return profile.verticalFrames == 1 ? super.getV1() : stripV(1);
        }

        private float stripV(int end) {
            int frames = profile.verticalFrames;
            int frame = Math.min(frames - 1, age * frames / lifetime);
            // Sample half a texel inside each frame to avoid bleeding from the next row.
            float inset = (0.5f - end) / sprite.contents().height();
            return sprite.getV((float) (frame + end) / frames + inset);
        }

        @Override public void extract(QuadParticleRenderState state, Camera camera, float partial) {
            if (flight != null) {
                super.extract(state, camera, partial);
                return;
            }
            if (profile.uprightBounds > 0) {
                var rotation = new Quaternionf().rotationY((float) Math.toRadians(-camera.yRot()));
                extractRotatedQuad(state, camera, rotation, partial);
                return;
            }
            if (profile.wave != null) {
                quadSize = profile.endSize * Math.clamp((age + partial) / lifetime, 0, 1);
                var rotation = new Quaternionf().rotationY(angle);
                extractRotatedQuad(state, camera, rotation, partial);
                extractRotatedQuad(state, camera, rotation.rotateY((float) Math.PI), partial);
                return;
            }
            if (profile.puff != null) {
                quadSize = randomizedSize * profile.puff.scale(age + partial, lifetime);
                super.extract(state, camera, partial);
                return;
            }
            if (profile.smoke != null) {
                if (!profile.smoke.randomSprite) setSprite(profile.frames.get(Math.min(profile.frames.size() - 1,
                        age * (profile.frames.size() - 1) / lifetime)));
                super.extract(state, camera, partial);
                return;
            }
            if (radialRotation != null) {
                setSprite(profile.frames.get(age * (profile.frames.size() - 1) / lifetime));
                quadSize = profile.startSize;
                var rotation = new Quaternionf(radialRotation).rotateY(angle);
                float step = (float) (Math.PI * 2 / profile.radialQuads);
                for (int i = 0; i < profile.radialQuads; i++) {
                    extractRotatedQuad(state, camera, rotation, partial);
                    rotation.rotateY(step);
                }
                return;
            }
            float time = age + partial;
            if (profile.trail != null) {
                float progress = Math.clamp(time / lifetime, 0, 1);
                setSprite(profile.frames.get(profile.trail.frameAt(time, profile.frames.size())));
                float opacity = profile.trail.alphaAt(time, progress, profile.fadeIn, profile.fadeOut);
                setAlpha(opacity);
                var color = profile.trail.colorAt(progress);
                setColor((float)color.x, (float)color.y, (float)color.z);
                quadSize = randomizedSize * (profile.trail.shrinkWithFade
                        ? opacity / Math.max(.001f, profile.trail.alpha)
                        : profile.trail.startScale + progress * profile.trail.growth);
                super.extract(state, camera, partial);
                return;
            }
            if (profile.burst != null) {
                float progress = Math.clamp(time / lifetime, 0, 1);
                setAlpha(profile.burst.alphaAt(progress, profile.fadeOut));
                quadSize = randomizedSize * (1 - progress * profile.burst.shrink);
                super.extract(state, camera, partial);
                return;
            }
            float progress = Math.clamp(time / lifetime, 0, 1);
            int index = Math.min(profile.frames.size() - 1, (int) (progress * profile.frames.size()));
            setSprite(profile.frames.get(index));
            if (profile.spin != null) {
                setAlpha(1 - progress);
                quadSize = profile.startSize + (profile.endSize - profile.startSize) * progress;
                super.extract(state, camera, partial);
                return;
            }
            float fade = Math.clamp((1 - progress) / profile.fadeOut, 0, 1);
            setAlpha(Math.min(1, time / profile.fadeIn) * fade * fade * (3 - 2 * fade));
            quadSize = profile.startSize + (profile.endSize - profile.startSize) * (1 - (1 - progress) * (1 - progress));
            if (profile.flat) {
                extractRotatedQuad(state, camera, new Quaternionf().rotationY(angle).rotateX(-(float) Math.PI / 2), partial);
            } else {
                super.extract(state, camera, partial);
            }
        }

        @Override protected Layer getLayer() { return radialRotation == null ? Layer.TRANSLUCENT : Layer.OPAQUE; }

        @Override protected int getLightCoords(float partial) {
            if (flight != null) return super.getLightCoords(partial);
            if (profile.wave != null || profile.uprightBounds > 0) return LightCoordsUtil.pack(15, 0);
            if (profile.puff != null) return profile.puff.blockLight() << 4;
            if (profile.smoke != null) return super.getLightCoords(partial);
            if (profile.spin != null) return (super.getLightCoords(partial) & 0xFF0000) | 0xF0;
            if (lightOrigin == null) return 0xF000F0;
            return level.hasChunk(SectionPos.blockToSectionCoord(lightOrigin.getX()),
                    SectionPos.blockToSectionCoord(lightOrigin.getZ()))
                    ? LightCoordsUtil.getLightCoords(level, lightOrigin) : 0;
        }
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
