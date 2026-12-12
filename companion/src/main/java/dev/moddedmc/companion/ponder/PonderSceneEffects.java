package dev.moddedmc.companion.ponder;

import com.google.gson.JsonObject;
import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.mixin.ParticleResourcesAccessor;
import dev.moddedmc.companion.mixin.RenderTypeAccessor;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.client.particle.Particle;
import net.minecraft.client.particle.ParticleProvider;
import net.minecraft.client.particle.SingleQuadParticle;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.client.renderer.rendertype.RenderSetup;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.state.level.QuadParticleRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.core.particles.ParticleTypes;
import net.minecraft.core.particles.SimpleParticleType;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.util.Mth;
import net.minecraft.util.RandomSource;
import net.minecraft.world.Difficulty;
import net.minecraft.world.entity.EntityTypes;
import net.minecraft.world.entity.monster.Creeper;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.material.FluidState;
import net.minecraft.world.phys.Vec3;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.jspecify.annotations.Nullable;

/** Native mobs and atlas particles owned by one playback. */
final class PonderSceneEffects {
    private static final int MAX_PARTICLES = 1024;
    private static final int MAX_ACTORS = 64;
    private static final Map<SingleQuadParticle.Layer, RenderType> PARTICLE_LAYERS = new LinkedHashMap<>();

    private record Emitter(SimpleParticleType type, Vec3 position, Vec3 velocity, int count, int end) {}
    private record SceneParticle(SimpleParticleType type, SingleQuadParticle particle, Vec3 origin, int start) {}
    private record Actor(String id, EntityRenderState state, int hurtTime) {}

    private record Quad(String id, int start, Vec3 origin, SingleQuadParticle.Layer layer, Vector3f center,
                        Quaternionf rotation, float size, float u0, float u1, float v0, float v1, int color,
                        int light) {}

    record Frame(List<Actor> actors, List<Quad> particles, Quaternionf orientation) {
        void submit(PoseStack pose, SubmitNodeCollector collector, List<Map<String, Object>> effects) {
            if (!actors.isEmpty()) {
                var dispatcher = Minecraft.getInstance().getEntityRenderDispatcher();
                var camera = new CameraRenderState();
                camera.orientation.set(orientation);
                for (var actor : actors) {
                    var state = actor.state();
                    dispatcher.submit(state, camera, state.x, state.y, state.z, pose, collector);
                    effects.add(Map.of("kind", "scene_entity", "id", actor.id(),
                            "entity", BuiltInRegistries.ENTITY_TYPE.getKey(state.entityType).toString(),
                            "position", List.of(state.x, state.y, state.z), "hurt_time", actor.hurtTime(),
                            "red_overlay", state instanceof LivingEntityRenderState living && living.hasRedOverlay));
                }
            }
            Map<SingleQuadParticle.Layer, List<Quad>> byLayer = new LinkedHashMap<>();
            for (var quad : particles) {
                byLayer.computeIfAbsent(quad.layer(), ignored -> new ArrayList<>()).add(quad);
                effects.add(Map.of("kind", "scene_particle", "particle", quad.id(), "start", quad.start(),
                        "position", List.of(quad.center().x, quad.center().y, quad.center().z),
                        "origin", List.of(quad.origin().x, quad.origin().y, quad.origin().z),
                        "size", quad.size(), "atlas", quad.layer().textureAtlasLocation().toString(),
                        "uv", List.of(quad.u0(), quad.u1(), quad.v0(), quad.v1())));
            }
            byLayer.forEach((layer, quads) -> collector.submitCustomGeometry(pose,
                    PARTICLE_LAYERS.computeIfAbsent(layer, PonderSceneEffects::renderType), (matrix, vertices) -> {
                        Vector3f point = new Vector3f();
                        for (var quad : quads) {
                            for (int i = 0; i < 4; i++) {
                                boolean right = i < 2, top = i == 1 || i == 2;
                                point.set(right ? 1 : -1, top ? 1 : -1, 0)
                                        .rotate(quad.rotation()).mul(quad.size()).add(quad.center());
                                vertices.addVertex(matrix, point.x, point.y, point.z)
                                        .setUv(right ? quad.u1() : quad.u0(), top ? quad.v0() : quad.v1())
                                        .setColor(quad.color()).setLight(quad.light());
                            }
                        }
                    }));
        }
    }

    private static RenderType renderType(SingleQuadParticle.Layer layer) {
        var setup = RenderSetup.builder(layer.pipeline()).withTexture("Sampler0", layer.textureAtlasLocation())
                .useLightmap();
        if (layer.translucent()) setup.sortOnUpload();
        return RenderTypeAccessor.moddedmc$create("moddedmc_ponder_particle", setup.createRenderSetup());
    }

    private final PonderPlayback playback;
    private final Map<String, Creeper> actors = new LinkedHashMap<>();
    private final List<Emitter> emitters = new ArrayList<>();
    private final List<SceneParticle> particles = new ArrayList<>();
    private final RandomSource random = RandomSource.create();
    private int nextActorId = -2;

    private @Nullable SceneLevel level;
    private final Camera particleCamera = new Camera();

    PonderSceneEffects(PonderPlayback playback) {
        this.playback = playback;
    }

    private SceneLevel level() {
        if (level == null) {
            var client = Minecraft.getInstance();
            var connection = client.getConnection();
            if (client.level == null || connection == null) throw new IllegalStateException("No client level for Ponder");
            level = new SceneLevel(playback, client.level, connection);
        }
        return level;
    }

    void entity(JsonObject json) {
        String id = json.get("id").getAsString();
        switch (json.get("action").getAsString()) {
            case "spawn" -> {
                if (!"minecraft:creeper".equals(json.get("entity").getAsString()))
                    throw new IllegalArgumentException("Unsupported Ponder entity");
                if (actors.size() >= MAX_ACTORS && !actors.containsKey(id))
                    throw new IllegalArgumentException("Too many Ponder entities");
                var entity = new Creeper(EntityTypes.CREEPER, level());
                entity.setId(nextActorId--);
                entity.setPos(vec(json, "pos"));
                entity.setOldPosAndRot();
                var previous = actors.put(id, entity);
                if (previous != null) previous.discard();
            }
            case "hurt" -> {
                var entity = actors.get(id);
                if (entity != null) entity.animateHurt(json.get("yaw").getAsFloat());
            }
            case "remove" -> {
                var entity = actors.remove(id);
                if (entity != null) entity.discard();
            }
            default -> throw new IllegalArgumentException("Unknown Ponder entity action");
        }
    }

    void emitter(JsonObject json, int start) {
        var type = switch (json.get("particle").getAsString()) {
            case "minecraft:cloud" -> ParticleTypes.CLOUD;
            case "minecraft:glow" -> ParticleTypes.GLOW;
            default -> throw new IllegalArgumentException("Unsupported Ponder particle");
        };
        int ticks = PonderScene.integer(json, "ticks", 1);
        int count = PonderScene.integer(json, "count", 1);
        if (ticks < 1 || ticks > 1200 || count < 1 || count > 64 || emitters.size() >= MAX_PARTICLES)
            throw new IllegalArgumentException("Invalid Ponder emitter size");
        level();
        emitters.add(new Emitter(type, vec(json, "pos"), vec(json, "velocity"), count, start + ticks));
    }

    private static Vec3 vec(JsonObject json, String key) {
        var values = json.getAsJsonArray(key);
        if (values.size() != 3) throw new IllegalArgumentException("Expected three coordinates");
        var value = new Vec3(values.get(0).getAsDouble(), values.get(1).getAsDouble(), values.get(2).getAsDouble());
        if (!Double.isFinite(value.x) || !Double.isFinite(value.y) || !Double.isFinite(value.z))
            throw new IllegalArgumentException("Nonfinite Ponder coordinates");
        return value;
    }

    void tick(int tick) {
        for (var entry : particles) if (entry.start() < tick - 1) entry.particle().tick();
        particles.removeIf(entry -> !entry.particle().isAlive());
        actors.values().removeIf(entity -> {
            entity.tickCount++;
            entity.setOldPosAndRot();
            entity.tick();
            if (entity.getY() <= -0.5) entity.discard();
            return !entity.isAlive();
        });
    }

    void emit(int tick) {
        if (emitters.isEmpty()) return;
        for (var emitter : emitters) {
            for (int i = 0; i < emitter.count() && particles.size() < MAX_PARTICLES; i++) {
                var particle = createParticle(emitter);
                if (particle instanceof SingleQuadParticle quad)
                    particles.add(new SceneParticle(emitter.type(), quad, emitter.position(), tick));
            }
        }
        emitters.removeIf(emitter -> emitter.end() <= tick + 1);
    }

    private @Nullable Particle createParticle(Emitter emitter) {
        var engine = Minecraft.getInstance().particleEngine;
        var resources = ((ParticleResourcesAccessor) engine).moddedmc$particleResources();
        int id = BuiltInRegistries.PARTICLE_TYPE.getId(emitter.type());
        @SuppressWarnings("unchecked") // The vanilla registry links each provider to its option type.
        var provider = (ParticleProvider<SimpleParticleType>) resources.getProviders().get(id);
        if (provider == null) return null;
        var pos = emitter.position();
        var velocity = emitter.velocity();
        return provider.createParticle(emitter.type(), level(), pos.x, pos.y, pos.z,
                velocity.x, velocity.y, velocity.z, random);
    }

    Frame frame(int tick, float partial, float pitch, float yaw) {
        var orientation = new Quaternionf().rotateY(-yaw * Mth.DEG_TO_RAD).rotateX(pitch * Mth.DEG_TO_RAD);
        var entities = new ArrayList<Actor>();
        if (!actors.isEmpty()) {
            var dispatcher = Minecraft.getInstance().getEntityRenderDispatcher();
            actors.forEach((id, entity) -> {
                var state = dispatcher.extractEntity(entity, partial);
                state.lightCoords = LightCoordsUtil.FULL_BRIGHT;
                entities.add(new Actor(id, state, entity.hurtTime));
            });
        }
        List<Quad> quads = new ArrayList<>();
        if (!particles.isEmpty()) {
            particleCamera.rotation().set(orientation);
            var renderState = new QuadParticleRenderState() {
                private String id;
                private int start;
                private Vec3 origin;

                void extract(SceneParticle particle) {
                    id = BuiltInRegistries.PARTICLE_TYPE.getKey(particle.type()).toString();
                    start = particle.start();
                    origin = particle.origin();
                    particle.particle().extract(this, particleCamera, partial);
                }

                @Override
                public void add(SingleQuadParticle.Layer layer, float x, float y, float z, float qx, float qy, float qz,
                                float qw, float size, float u0, float u1, float v0, float v1, int color, int light) {
                    quads.add(new Quad(id, start, origin, layer, new Vector3f(x, y, z), new Quaternionf(qx, qy, qz, qw),
                            size, u0, u1, v0, v1, color, light));
                }
            };
            // The release moves newly emitted particles into the renderable list on the next tick.
            for (var particle : particles) if (particle.start() < tick) renderState.extract(particle);
        }
        return new Frame(List.copyOf(entities), List.copyOf(quads), orientation);
    }

    private static final class SceneLevel extends ClientLevel {
        private final PonderPlayback playback;

        SceneLevel(PonderPlayback playback, ClientLevel connected,
                   ClientPacketListener connection) {
            super(connection, new ClientLevelData(Difficulty.NORMAL, false, true), connected.dimension(),
                    connected.dimensionTypeRegistration(), 0, 0, Minecraft.getInstance().levelExtractor,
                    false, 0, connected.getSeaLevel());
            this.playback = playback;
        }

        @Override
        public BlockState getBlockState(BlockPos pos) {
            var block = playback.blocks.get(PonderPlayback.key(pos.getX(), pos.getY(), pos.getZ()));
            if (block == null || !block.visible || block.hiddenAt != Integer.MIN_VALUE)
                return Blocks.AIR.defaultBlockState();
            return playback.scene.palette.get(block.palette).state();
        }

        @Override
        public FluidState getFluidState(BlockPos pos) {
            return getBlockState(pos).getFluidState();
        }

        @Override
        public BlockGetter getChunkForCollisions(int x, int z) {
            return this;
        }
    }
}
