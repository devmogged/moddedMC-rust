package dev.moddedmc.companion;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.math.Axis;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.Model;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.model.geom.PartPose;
import net.minecraft.client.model.geom.builders.CubeDeformation;
import net.minecraft.client.model.geom.builders.CubeListBuilder;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import org.slf4j.LoggerFactory;
import org.joml.Vector3f;

/** Pack-provided native model parts. Invalid or unavailable data leaves the carrier renderer intact. */
public final class MobModels {
    private static final String PREFIX = "moddedmc/mob_models/";
    private static final int MAX_PARTS = 256;
    private static final int MAX_SCATTER_INSTANCES = 512;
    private static volatile Map<Identifier, Definition> definitions = Map.of();
    private static volatile boolean hasAmbientEmitters;
    private static volatile boolean hasIdleModels;

    public interface Holder {
        Frame moddedmc$mobFrame();
        void moddedmc$mobFrame(Frame frame);
    }

    public interface ProjectileHolder {
        ProjectileFrame moddedmc$projectileFrame();
        void moddedmc$projectileFrame(ProjectileFrame frame);
    }

    public enum ActorPass { CUTOUT, TRANSLUCENT, OUTLINE }

    public record ProjectileFrame(Frame model, float yaw, float pitch, MobPresentation.ActorStyle style) {
        public ProjectileFrame(Frame model, float yaw, float pitch) {
            this(model, yaw, pitch, MobPresentation.ActorStyle.LEGACY);
        }

        public ProjectileFrame {
            if (style.orientation() == MobPresentation.ActorOrientation.UPRIGHT) {
                yaw = 0;
                pitch = 0;
            }
        }

        public ActorPass pass(boolean outline) {
            if (outline) return ActorPass.OUTLINE;
            return style.material() == MobPresentation.ActorMaterial.TRANSLUCENT
                    ? ActorPass.TRANSLUCENT : ActorPass.CUTOUT;
        }

        public int color(boolean outline) {
            return outline ? -1 : style.argb();
        }
    }

    public record Frame(Definition definition, Identifier texture, Identifier overlay, String pose, float age,
                        float walk, float speed, float headYaw, float headPitch, boolean baby,
                        Identifier kind, String variant, Map<String, MobPresentation.PartTransform> parts,
                        String material, Frame baseFrame, float gameTime, MobPresentation.ScatterFrame scatter,
                        List<Attachment> attachments, float entityAge, float loopAge) {
        /** Existing callers retain the unmodified elapsed pose age and optional living clock. */
        public Frame(Definition definition, Identifier texture, Identifier overlay, String pose, float age,
                     float walk, float speed, float headYaw, float headPitch, boolean baby,
                     Identifier kind, String variant, Map<String, MobPresentation.PartTransform> parts,
                     String material, Frame baseFrame, float gameTime, MobPresentation.ScatterFrame scatter,
                     List<Attachment> attachments, float entityAge) {
            this(definition, texture, overlay, pose, age, walk, speed, headYaw, headPitch, baby, kind,
                    variant, parts, material, baseFrame, gameTime, scatter, attachments, entityAge, Float.NaN);
        }

        /** Legacy/nonliving callers do not supply a rendered living-entity clock. */
        public Frame(Definition definition, Identifier texture, Identifier overlay, String pose, float age,
                     float walk, float speed, float headYaw, float headPitch, boolean baby,
                     Identifier kind, String variant, Map<String, MobPresentation.PartTransform> parts,
                     String material, Frame baseFrame, float gameTime, MobPresentation.ScatterFrame scatter,
                     List<Attachment> attachments) {
            this(definition, texture, overlay, pose, age, walk, speed, headYaw, headPitch, baby, kind,
                    variant, parts, material, baseFrame, gameTime, scatter, attachments, Float.NaN);
        }

        public Frame(Definition definition, Identifier texture, Identifier overlay, String pose, float age,
                     float walk, float speed, float headYaw, float headPitch, boolean baby,
                     Identifier kind, String variant, Map<String, MobPresentation.PartTransform> parts,
                     String material, Frame baseFrame, float gameTime) {
            this(definition, texture, overlay, pose, age, walk, speed, headYaw, headPitch, baby,
                    kind, variant, parts, material, baseFrame, gameTime, null, List.of());
        }
        public Frame(Definition definition, Identifier texture, Identifier overlay, String pose, float age,
                     float walk, float speed, float headYaw, float headPitch, boolean baby,
                     Identifier kind, String variant, Map<String, MobPresentation.PartTransform> parts,
                     String material, Frame baseFrame, float gameTime, MobPresentation.ScatterFrame scatter) {
            this(definition, texture, overlay, pose, age, walk, speed, headYaw, headPitch, baby,
                    kind, variant, parts, material, baseFrame, gameTime, scatter, List.of());
        }
        public Frame(Definition definition, Identifier texture, Identifier overlay, String pose, float age,
                     float walk, float speed, float headYaw, float headPitch, boolean baby,
                     Identifier kind, String variant, Map<String, MobPresentation.PartTransform> parts,
                     String material) {
            this(definition, texture, overlay, pose, age, walk, speed, headYaw, headPitch, baby,
                    kind, variant, parts, material, null, 0);
        }

        public Frame(Definition definition, Identifier texture, Identifier overlay, String pose, float age,
                     float walk, float speed, float headYaw, float headPitch, boolean baby,
                     Identifier kind, String variant) {
            this(definition, texture, overlay, pose, age, walk, speed, headYaw, headPitch, baby,
                    kind, variant, Map.of(), "");
        }

        public Frame forMaterial(String material) {
            return new Frame(definition, texture, overlay, pose, age, walk, speed, headYaw, headPitch,
                    baby, kind, variant, parts, material, baseFrame == null ? this : baseFrame, gameTime,
                    scatter, List.of(), entityAge, loopAge);
        }
    }
    /** A baked model in block coordinates, relative to a posed native bone. */
    public record Attachment(String bone, Identifier model, float[] translation, float[] rotation) {}
    private enum Operation { ROTATE, MOVE, SCALE }
    private record Transform(String part, Operation operation, float[] value) {}
    private record Keyframe(int ticks, List<Transform> transforms) {}
    private record Part(String parent, float[] pivot, float[] rotation, JsonArray cubes, JsonArray faces,
                        Vector3f faceNormal) {}
    public record HealthVariant(float below, String variant) {}

    public record Definition(NativeModel model, Identifier texture, Map<String, Identifier> variants,
                             List<HealthVariant> healthVariants, boolean customDeathAnimation, Float deathYaw,
                             Map<String, Identifier> overlays,
                             float scale, List<String> hidden, Map<String, List<String>> variantHidden,
                             Set<String> baseParts, Map<String, Material> materials, ScatterModel scatter,
                             Map<String, List<Attachment>> overlayAttachments, Float shadowRadius, MobAmbientEmitter ambientParticles,
                             MaterialMode overlayMode, List<MobEquipmentAnchors.Anchor> equipmentAnchors) {
        public Definition(NativeModel model, Identifier texture, Map<String, Identifier> variants,
                             List<HealthVariant> healthVariants, boolean customDeathAnimation,
                             Map<String, Identifier> overlays,
                             float scale, List<String> hidden, Map<String, List<String>> variantHidden,
                             Set<String> baseParts, Map<String, Material> materials, ScatterModel scatter,
                             Map<String, List<Attachment>> overlayAttachments, Float shadowRadius, MobAmbientEmitter ambientParticles,
                             MaterialMode overlayMode, List<MobEquipmentAnchors.Anchor> equipmentAnchors) {
            this(model, texture, variants, healthVariants, customDeathAnimation, null,
                    overlays, scale, hidden, variantHidden, baseParts, materials, scatter,
                    overlayAttachments, shadowRadius, ambientParticles, overlayMode, equipmentAnchors);
        }

        public Definition {
            healthVariants = List.copyOf(healthVariants);
            equipmentAnchors = List.copyOf(equipmentAnchors);
        }

        public Definition(NativeModel model, Identifier texture, Map<String, Identifier> variants,
                          Map<String, Identifier> overlays, float scale, List<String> hidden,
                          Map<String, List<String>> variantHidden, Set<String> baseParts,
                          Map<String, Material> materials, ScatterModel scatter,
                          Map<String, List<Attachment>> overlayAttachments, Float shadowRadius,
                          MobAmbientEmitter ambientParticles, MaterialMode overlayMode,
                          List<MobEquipmentAnchors.Anchor> equipmentAnchors) {
            this(model, texture, variants, List.of(), false, overlays, scale, hidden, variantHidden, baseParts, materials,
                    scatter, overlayAttachments, shadowRadius, ambientParticles, overlayMode, equipmentAnchors);
        }

        /** Existing definitions have no living-equipment anchors. */
        public Definition(NativeModel model, Identifier texture, Map<String, Identifier> variants,
                          Map<String, Identifier> overlays, float scale, List<String> hidden,
                          Map<String, List<String>> variantHidden, Set<String> baseParts,
                          Map<String, Material> materials, ScatterModel scatter,
                          Map<String, List<Attachment>> overlayAttachments, Float shadowRadius,
                          MobAmbientEmitter ambientParticles, MaterialMode overlayMode) {
            this(model, texture, variants, overlays, scale, hidden, variantHidden, baseParts, materials,
                    scatter, overlayAttachments, shadowRadius, ambientParticles, overlayMode, List.of());
        }

        /** Existing model definitions use blended overlays. */
        public Definition(NativeModel model, Identifier texture, Map<String, Identifier> variants,
                          Map<String, Identifier> overlays, float scale, List<String> hidden,
                          Map<String, List<String>> variantHidden, Set<String> baseParts,
                          Map<String, Material> materials, ScatterModel scatter,
                          Map<String, List<Attachment>> overlayAttachments, Float shadowRadius,
                          MobAmbientEmitter ambientParticles) {
            this(model, texture, variants, overlays, scale, hidden, variantHidden, baseParts, materials,
                    scatter, overlayAttachments, shadowRadius, ambientParticles, MaterialMode.TRANSLUCENT);
        }

        String variantAt(float fraction, String fallback) {
            for (var rule : healthVariants) {
                if (fraction < rule.below()) return rule.variant();
            }
            return fallback;
        }

        private String variant(LivingEntity entity, String fallback) {
            return healthVariants.isEmpty() ? fallback : variantAt(entity.getHealth() / entity.getMaxHealth(), fallback);
        }
    }
    public record ScatterModel(String part, String prefix, long first, int limit, float[] frequency, float[] phase) {}
    public enum MaterialMode {
        TRANSLUCENT, EMISSIVE, CUTOUT, ADDITIVE, TRANSLUCENT_EMISSIVE;

        public net.minecraft.client.renderer.rendertype.RenderType renderType(Identifier texture) {
            return switch (this) {
                case TRANSLUCENT -> RenderTypes.entityTranslucent(texture);
                case EMISSIVE -> RenderTypes.eyes(texture);
                case TRANSLUCENT_EMISSIVE -> RenderTypes.entityTranslucentEmissive(texture);
                case CUTOUT -> RenderTypes.entityCutout(texture);
                // Static UVs on the vanilla additive, unlit entity pipeline.
                case ADDITIVE -> RenderTypes.energySwirl(texture, 0, 0);
            };
        }
    }
    public record Material(Identifier texture, MaterialMode mode, Set<String> parts, String uvScalePart,
                           MobVertexWave vertexWave, MobOpacity opacity, String variant,
                           net.minecraft.client.renderer.rendertype.RenderType renderType) {
        public int alpha(Frame frame) {
            if (!variant.isEmpty() && !variant.equals(frame.variant())) return 0;
            return opacity.alpha(frame.pose().isEmpty() ? "idle" : frame.pose(), frame.age());
        }

        public Material(Identifier texture, MaterialMode mode, Set<String> parts, String uvScalePart,
                        MobVertexWave vertexWave) {
            this(texture, mode, parts, uvScalePart, vertexWave, new MobOpacity(1f, Map.of()), "",
                    mode.renderType(texture));
        }

        public net.minecraft.client.renderer.texture.UvMapping uvMapping(Frame frame) {
            var part = frame.parts().get(uvScalePart);
            if (part == null) return null;
            var scale = part.uvScale();
            return new net.minecraft.client.renderer.texture.UvMapping() {
                public float getU(float u) { return u * scale.x(); }
                public float getV(float v) { return v * scale.y(); }
            };
        }
    }

    static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.fromNamespaceAndPath("moddedmc", "mob_models"),
                (ResourceManagerReloadListener) MobModels::reload);
    }

    private static void reload(ResourceManager manager) {
        var next = new HashMap<Identifier, Definition>();
        for (var resource : manager.listResources("moddedmc/mob_models",
                id -> id.getPath().startsWith(PREFIX) && id.getPath().endsWith(".json")).entrySet()) {
            var id = resource.getKey();
            try (var reader = resource.getValue().openAsReader()) {
                String path = id.getPath().substring(PREFIX.length(), id.getPath().length() - 5);
                var kind = Identifier.fromNamespaceAndPath(id.getNamespace(), path);
                var definition = parse(JsonParser.parseReader(reader).getAsJsonObject());
                if (manager.getResource(definition.texture()).isPresent()
                        && definition.variants().values().stream().allMatch(texture -> manager.getResource(texture).isPresent())
                        && definition.materials().values().stream().allMatch(material -> manager.getResource(material.texture()).isPresent())) {
                    next.put(kind, definition);
                }
            } catch (Exception error) {
                LoggerFactory.getLogger("moddedmc").warn("Invalid mob model {}", id, error);
            }
        }
        definitions = Map.copyOf(next);
        hasIdleModels = next.values().stream().anyMatch(MobModels::hasIdle);
        hasAmbientEmitters = next.values().stream().anyMatch(definition -> definition.ambientParticles() != null);
    }

    /** Called once after an actual local entity tick, never on packet receipt or render. */
    public static void emitAmbient(net.minecraft.world.entity.Entity entity) {
        if (!hasAmbientEmitters || !Companion.negotiated()
                || !(entity instanceof net.minecraft.world.entity.LivingEntity living) || !living.isAlive()) return;
        var presentation = MobPresentation.state(entity);
        if (presentation == null) return;
        var definition = definitions.get(presentation.kind());
        if (definition == null || definition.ambientParticles() == null) return;
        var emitter = definition.ambientParticles();
        var part = presentation.parts().get(emitter.sizePart());
        if (part == null) return;
        float size = emitter.size(part.uvScale().x());
        int count = emitter.count(size);
        if (count > 0) CustomParticles.emitTracked(Minecraft.getInstance(), emitter.particle(), entity,
                count, emitter.width(size));
    }

    private static boolean hasIdle(Definition definition) {
        return definition != null && definition.model().clips != null
                && definition.model().clips.poses().containsKey("idle");
    }

    public static boolean replacesAmbientEffects(LivingEntity entity) {
        if (!hasIdleModels) return false;
        var kind = MobPresentation.trackedKind(entity);
        return kind != null && hasIdle(definitions.get(kind));
    }

    public static Frame frame(LivingEntity entity, MobPresentation.State presentation, LivingEntityRenderState state, float delta) {
        // A mob with disabled AI may never publish a pose. Only a matching
        // tracked identity and a loaded idle clip can replace its carrier.
        if (presentation == null) {
            if (!hasIdleModels) return null;
            var kind = MobPresentation.trackedKind(entity);
            if (kind == null) return null;
            var definition = definitions.get(kind);
            if (!hasIdle(definition)) return null;
            var variant = definition.variant(entity, "");
            var texture = definition.variants().getOrDefault(variant, definition.texture());
            return new Frame(definition, texture, null, "idle", state.ageInTicks,
                    state.walkAnimationPos, state.walkAnimationSpeed, state.yRot, state.xRot, state.isBaby, kind, variant);
        }
        if (!Companion.negotiated()) return null;
        var definition = definitions.get(presentation.kind());
        if (definition == null) return null;
        var variant = definition.variant(entity, presentation.variant());
        return presentedFrame(definition, presentation, state, delta, variant, gameTime(delta));
    }

    static Frame presentedFrame(Definition definition, MobPresentation.State presentation,
                                LivingEntityRenderState state, float delta, String variant, float gameTime) {
        // A carrier can retain its interpolated body heading after the server resets
        // its look. Resolve the authored heading before capturing the model's head angles.
        if (definition.deathYaw() != null && "death".equals(presentation.pose())) {
            state.bodyRot = definition.deathYaw();
            state.yRot = 0;
            state.xRot = 0;
        }
        var texture = definition.variants().getOrDefault(variant, definition.texture());
        return new Frame(definition, texture, definition.overlays().get(presentation.overlay()),
                presentation.pose(), presentation.age() + delta,
                state.walkAnimationPos, state.walkAnimationSpeed, state.yRot, state.xRot, state.isBaby,
                presentation.kind(), variant, presentation.sampledParts(delta), "", null, gameTime,
                presentation.sampledScatter(delta), definition.overlayAttachments().getOrDefault(presentation.overlay(), List.of()),
                state.ageInTicks, definition.model().cycleAge(presentation.pose(), presentation.age(), delta));
    }

    private static float gameTime(float delta) {
        var level = Minecraft.getInstance().level;
        return level == null ? 0 : (Math.floorMod(level.getGameTime(), 24000L) + delta) / 24000f;
    }

    public static void submitAttachments(Frame frame, PoseStack pose, SubmitNodeCollector collector,
                                         int light, int overlay, int outline) {
        if (frame.attachments().isEmpty()) return;
        var client = Minecraft.getInstance();
        var model = frame.definition().model();
        // The body is submitted to a deferred queue; sample the same pose now for the item matrices.
        model.setupAnim(frame);
        for (var attachment : frame.attachments()) {
            pose.pushPose();
            if (model.applyBonePose(attachment.bone(), pose)) {
                var t = attachment.translation();
                var r = attachment.rotation();
                pose.translate(t[0], t[1], t[2]);
                pose.rotate(Axis.XP.rotationDegrees(r[0]));
                pose.rotate(Axis.YP.rotationDegrees(r[1]));
                pose.rotate(Axis.ZP.rotationDegrees(r[2]));
                // NONE renders a baked model about its center; restore the authored block origin.
                pose.translate(.5f, .5f, .5f);
                var stack = new ItemStack(Items.PAPER);
                stack.set(DataComponents.ITEM_MODEL, attachment.model());
                var rendering = new ItemStackRenderState();
                client.getItemModelResolver().updateForTopItem(rendering, stack,
                        ItemDisplayContext.NONE, client.level, null, 0);
                rendering.submit(pose, collector, light, overlay, outline);
            }
            pose.popPose();
        }
    }

    public static boolean hasProjectileModel(MobPresentation.State presentation) {
        return definitions.containsKey(presentation.kind());
    }

    public static Frame projectileFrame(MobPresentation.State presentation, float delta) {
        if (presentation == null || !Companion.negotiated()) return null;
        var definition = definitions.get(presentation.kind());
        if (definition == null) return null;
        var texture = definition.variants().getOrDefault(presentation.variant(), definition.texture());
        return new Frame(definition, texture, definition.overlays().get(presentation.overlay()), presentation.pose(), presentation.age() + delta,
                0, 0, 0, 0, false, presentation.kind(), presentation.variant(), presentation.sampledParts(delta),
                "", null, gameTime(delta), presentation.sampledScatter(delta), List.of(), Float.NaN,
                definition.model().cycleAge(presentation.pose(), presentation.age(), delta));
    }

    private static float finite(float value) {
        if (!Float.isFinite(value) || Math.abs(value) > 4096) throw new IllegalArgumentException("model coordinate");
        return value;
    }

    private static float[] vector(JsonArray value, int length) {
        if (value.size() != length) throw new IllegalArgumentException("model vector");
        float[] result = new float[length];
        for (int i = 0; i < length; i++) result[i] = finite(value.get(i).getAsFloat());
        return result;
    }

    private static Identifier texture(String value) {
        var id = Identifier.parse(value);
        if (!id.getPath().startsWith("textures/entity/") || !id.getPath().endsWith(".png"))
            throw new IllegalArgumentException("entity texture");
        return id;
    }

    private static Map<String, Identifier> textureKeys(JsonObject json, JsonArray textures, String field) {
        var result = new HashMap<String, Identifier>();
        if (json.has(field)) {
            for (var entry : json.getAsJsonObject(field).entrySet()) {
                var id = texture(entry.getValue().getAsString());
                if (textures.asList().stream().noneMatch(value -> value.getAsString().equals(id.toString())))
                    throw new IllegalArgumentException("unlisted mob texture");
                result.put(name(entry.getKey()), id);
            }
        }
        return Map.copyOf(result);
    }

    private static Float deathYaw(JsonObject json) {
        var value = json.get("death_yaw");
        if (value == null) return null;
        if (!customDeathAnimation(json) || !value.isJsonPrimitive()
                || !value.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("death_yaw requires a custom death animation and numeric yaw");
        float yaw = finite(value.getAsFloat());
        if (Math.abs(yaw) > 180) throw new IllegalArgumentException("death_yaw outside [-180, 180]");
        return yaw;
    }

    private static boolean customDeathAnimation(JsonObject json) {
        var flag = json.get("custom_death_animation");
        if (flag == null) return false;
        if (!flag.isJsonPrimitive() || !flag.getAsJsonPrimitive().isBoolean()) {
            throw new IllegalArgumentException("custom_death_animation must be a boolean");
        }
        return flag.getAsBoolean();
    }

    private static List<HealthVariant> healthVariants(JsonObject json, Map<String, Identifier> variants) {
        if (!json.has("health_variants")) return List.of();
        var entries = json.getAsJsonArray("health_variants");
        if (entries.size() > 16) throw new IllegalArgumentException("health variant count");
        var rules = new ArrayList<HealthVariant>();
        float previous = 0;
        for (var entry : entries) {
            var rule = entry.getAsJsonObject();
            var threshold = rule.get("below");
            if (threshold == null || !threshold.isJsonPrimitive() || !threshold.getAsJsonPrimitive().isNumber())
                throw new IllegalArgumentException("health variant fraction");
            float below = finite(threshold.getAsFloat());
            var variant = rule.get("variant");
            if (below <= previous || below > 1 || variant == null || !variant.isJsonPrimitive()
                    || !variant.getAsJsonPrimitive().isString() || !variants.containsKey(variant.getAsString()))
                throw new IllegalArgumentException("invalid health variant");
            rules.add(new HealthVariant(below, variant.getAsString()));
            previous = below;
        }
        return List.copyOf(rules);
    }

    private static String name(String value) {
        if (!value.matches("[A-Za-z0-9_.-]{1,64}")) throw new IllegalArgumentException("part name");
        return value;
    }

    static Definition parse(JsonObject json) {
        if (json.get("version").getAsInt() != 1
                || !json.get("coordinates").getAsString().equals("citadel_model_pixels_radians"))
            throw new IllegalArgumentException("model version");
        var dimensions = vector(json.getAsJsonArray("texture_size"), 2);
        for (float dimension : dimensions)
            if (dimension < 1 || dimension > 4096 || dimension != (int) dimension)
                throw new IllegalArgumentException("texture dimension");
        var textures = json.getAsJsonArray("textures");
        if (textures.isEmpty() || textures.size() > 64) throw new IllegalArgumentException("texture count");
        var base = texture(textures.get(0).getAsString());
        float scale = json.has("scale") ? finite(json.get("scale").getAsFloat()) : 1;
        if (scale <= 0 || scale > 16) throw new IllegalArgumentException("model scale");
        Float shadowRadius = null;
        if (json.has("shadow_radius")) {
            var value = json.get("shadow_radius");
            if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber())
                throw new IllegalArgumentException("model shadow radius");
            shadowRadius = value.getAsFloat();
            if (!Float.isFinite(shadowRadius) || shadowRadius < 0 || shadowRadius > 32)
                throw new IllegalArgumentException("model shadow radius");
        }
        var parts = new LinkedHashMap<String, Part>();
        var entries = json.getAsJsonArray("parts");
        if (entries.isEmpty() || entries.size() > MAX_PARTS) throw new IllegalArgumentException("part count");
        int cubes = 0;
        for (var value : entries) {
            var part = value.getAsJsonObject();
            var id = name(part.get("name").getAsString());
            var parent = part.has("parent") ? name(part.get("parent").getAsString()) : null;
            var boxes = part.getAsJsonArray("cubes");
            var faces = part.has("faces") ? part.getAsJsonArray("faces") : new JsonArray();
            Vector3f faceNormal = null;
            if (part.has("face_normal")) {
                var normal = vector(part.getAsJsonArray("face_normal"), 3);
                faceNormal = new Vector3f(normal[0], normal[1], normal[2]);
                if (faceNormal.lengthSquared() < 1e-10f || faces.isEmpty())
                    throw new IllegalArgumentException("invalid face normal");
                faceNormal.normalize();
            }
            cubes += boxes.size() + faces.size();
            if (cubes > 2048 || parts.put(id, new Part(parent, vector(part.getAsJsonArray("pivot"), 3),
                    vector(part.getAsJsonArray("rotation"), 3), boxes, faces, faceNormal)) != null)
                throw new IllegalArgumentException("duplicate part or cube limit");
        }
        var children = new HashMap<String, List<String>>();
        var roots = new LinkedHashMap<String, ModelPart>();
        for (var entry : parts.entrySet()) {
            var parent = entry.getValue().parent();
            if (parent != null) {
                if (!parts.containsKey(parent)) throw new IllegalArgumentException("unknown parent");
                children.computeIfAbsent(parent, ignored -> new ArrayList<>()).add(entry.getKey());
            }
        }
        var models = new HashMap<String, ModelPart>();
        for (int i = 0; i < parts.size(); i++) {
            int before = models.size();
            for (var entry : parts.entrySet()) {
                var id = entry.getKey();
                var part = entry.getValue();
                var descendants = children.getOrDefault(id, List.of());
                if (models.containsKey(id) || !descendants.stream().allMatch(models::containsKey)) continue;
                var builder = CubeListBuilder.create();
                for (var value : part.cubes()) {
                    var box = value.getAsJsonObject();
                    var uv = vector(box.getAsJsonArray("uv"), 2);
                    var origin = vector(box.getAsJsonArray("origin"), 3);
                    var size = vector(box.getAsJsonArray("size"), 3);
                    for (float dimension : size)
                        if (dimension < 0) throw new IllegalArgumentException("negative cube size");
                    builder.texOffs((int) uv[0], (int) uv[1]).mirror(box.get("mirror").getAsBoolean())
                            .addBox(origin[0], origin[1], origin[2], size[0], size[1], size[2],
                                    new CubeDeformation(finite(box.get("inflate").getAsFloat())));
                }
                var geometry = new ArrayList<ModelPart.Cube>();
                for (var box : builder.getCubes()) geometry.add(box.bake((int) dimensions[0], (int) dimensions[1]));
                for (var face : part.faces()) geometry.add(bakeFace(face.getAsJsonArray(), part.faceNormal()));
                var bakedChildren = new LinkedHashMap<String, ModelPart>();
                for (String child : descendants) bakedChildren.put(child, models.get(child));
                var p = part.pivot();
                var r = part.rotation();
                var baked = new ModelPart(List.copyOf(geometry), bakedChildren);
                var pose = PartPose.offsetAndRotation(p[0], p[1], p[2], r[0], r[1], r[2]);
                baked.setInitialPose(pose);
                baked.loadPose(pose);
                models.put(id, baked);
                if (part.parent() == null) roots.put(id, baked);
            }
            if (models.size() == parts.size()) break;
            if (models.size() == before) throw new IllegalArgumentException("cyclic parent");
        }
        var root = new ModelPart(List.of(), roots);
        root.setInitialPose(PartPose.ZERO);
        root.loadPose(PartPose.ZERO);
        var animations = new HashMap<String, List<Keyframe>>();
        for (var animation : json.getAsJsonObject("keyframes").entrySet()) {
            var frames = new ArrayList<Keyframe>();
            int total = 0;
            for (var frameValue : animation.getValue().getAsJsonArray()) {
                var frame = frameValue.getAsJsonObject();
                int ticks = frame.get("ticks").getAsInt();
                if (ticks < 1 || ticks > 1200 || (total += ticks) > 12000)
                    throw new IllegalArgumentException("keyframe duration");
                var transforms = new ArrayList<Transform>();
                var scaledParts = new HashSet<String>();
                for (var transformValue : frame.getAsJsonArray("transforms")) {
                    var transform = transformValue.getAsJsonObject();
                    var part = transform.get("part").getAsString();
                    var operation = switch (transform.get("operation").getAsString()) {
                        case "rotate" -> Operation.ROTATE;
                        case "move" -> Operation.MOVE;
                        case "scale" -> Operation.SCALE;
                        default -> throw new IllegalArgumentException("keyframe transform operation");
                    };
                    if (!models.containsKey(part) || transforms.size() >= 1024)
                        throw new IllegalArgumentException("keyframe transform");
                    var value = vector(transform.getAsJsonArray("value"), 3);
                    if (operation == Operation.SCALE) {
                        if (!scaledParts.add(part)) throw new IllegalArgumentException("duplicate part scale");
                        for (float factor : value)
                            if (factor < 0 || factor > 16) throw new IllegalArgumentException("part scale");
                    }
                    transforms.add(new Transform(part, operation, value));
                }
                frames.add(new Keyframe(ticks, List.copyOf(transforms)));
            }
            animations.put(name(animation.getKey()), List.copyOf(frames));
        }
        var hidden = json.has("hidden") ? readHidden(json.getAsJsonArray("hidden"), models) : List.<String>of();
        var variantHidden = new HashMap<String, List<String>>();
        if (json.has("variant_hidden")) {
            var variantsWithHiddenParts = json.getAsJsonObject("variant_hidden").entrySet();
            if (variantsWithHiddenParts.size() > 64) throw new IllegalArgumentException("too many hidden part variants");
            for (var entry : variantsWithHiddenParts) {
                variantHidden.put(name(entry.getKey()), readHidden(entry.getValue().getAsJsonArray(), models));
            }
        }
        var holdFinal = new HashSet<String>();
        if (json.has("hold_final_poses")) {
            var poses = json.getAsJsonArray("hold_final_poses");
            if (poses.size() > animations.size()) throw new IllegalArgumentException("too many held poses");
            for (var value : poses) {
                var pose = name(value.getAsString());
                if (!animations.containsKey(pose) || !holdFinal.add(pose))
                    throw new IllegalArgumentException("invalid held pose");
            }
        }
        var loopDurations = new HashMap<String, Integer>();
        if (json.has("loop_poses")) {
            var value = json.get("loop_poses");
            if (!value.isJsonArray()) throw new IllegalArgumentException("loop poses must be an array");
            var poses = value.getAsJsonArray();
            if (poses.isEmpty() || poses.size() > animations.size())
                throw new IllegalArgumentException("invalid loop pose count");
            for (var entry : poses) {
                if (!entry.isJsonPrimitive() || !entry.getAsJsonPrimitive().isString())
                    throw new IllegalArgumentException("loop pose must be a string");
                var pose = name(entry.getAsString());
                var frames = animations.get(pose);
                if (frames == null || frames.isEmpty() || holdFinal.contains(pose)
                        || loopDurations.putIfAbsent(pose, frames.stream().mapToInt(Keyframe::ticks).sum()) != null)
                    throw new IllegalArgumentException("invalid loop pose");
            }
        }
        Set<String> baseParts = json.has("base_parts")
                ? Set.copyOf(readHidden(json.getAsJsonArray("base_parts"), models)) : Set.copyOf(models.keySet());
        var clips = MobClips.read(json.getAsJsonObject("vanilla_animations"), models);
        var variants = textureKeys(json, textures, "variant_textures");
        var materials = new LinkedHashMap<String, Material>();
        if (json.has("materials")) {
            var layers = json.getAsJsonObject("materials").entrySet();
            if (layers.size() > 8) throw new IllegalArgumentException("material count");
            var poses = new HashSet<>(animations.keySet());
            if (clips != null) poses.addAll(clips.poses().keySet());
            for (var entry : layers) {
                var layer = entry.getValue().getAsJsonObject();
                var id = texture(layer.get("texture").getAsString());
                if (textures.asList().stream().noneMatch(value -> value.getAsString().equals(id.toString())))
                    throw new IllegalArgumentException("unlisted material texture");
                var mode = switch (layer.get("mode").getAsString()) {
                    case "translucent" -> MaterialMode.TRANSLUCENT;
                    case "emissive" -> MaterialMode.EMISSIVE;
                    case "translucent_emissive" -> MaterialMode.TRANSLUCENT_EMISSIVE;
                    case "additive" -> MaterialMode.ADDITIVE;
                    case "cutout" -> MaterialMode.CUTOUT;
                    default -> throw new IllegalArgumentException("material mode");
                };
                var selected = Set.copyOf(readHidden(layer.getAsJsonArray("parts"), models));
                if (selected.isEmpty()) throw new IllegalArgumentException("empty material");
                String uvScalePart = layer.has("uv_scale_part") ? name(layer.get("uv_scale_part").getAsString()) : "";
                if (!uvScalePart.isEmpty() && !models.containsKey(uvScalePart))
                    throw new IllegalArgumentException("unknown material UV scale part");
                MobVertexWave wave = null;
                if (layer.has("vertex_wave")) {
                    if (mode != MaterialMode.TRANSLUCENT) throw new IllegalArgumentException("wave material mode");
                    var spec = layer.getAsJsonObject("vertex_wave");
                    var amplitude = vector(spec.getAsJsonArray("amplitude"), 3);
                    var phase = vector(spec.getAsJsonArray("phase"), 3);
                    float speed = finite(spec.get("speed").getAsFloat());
                    for (float value : amplitude)
                        if (Math.abs(value) > 1) throw new IllegalArgumentException("wave amplitude");
                    for (float value : phase)
                        if (Math.abs(value) > 16) throw new IllegalArgumentException("wave phase");
                    if (Math.abs(speed) > 6000) throw new IllegalArgumentException("wave speed");
                    wave = new MobVertexWave(amplitude, phase, speed, spec.get("absolute_y").getAsBoolean());
                }
                String variant = layer.has("variant") ? name(layer.get("variant").getAsString()) : "";
                if (!variant.isEmpty() && !variants.containsKey(variant))
                    throw new IllegalArgumentException("unknown material variant");
                materials.put(name(entry.getKey()), new Material(id, mode, selected, uvScalePart, wave,
                        MobOpacity.read(layer, poses), variant, mode.renderType(id)));
            }
        }
        ScatterModel scatter = null;
        if (json.has("scatter")) {
            var spec = json.getAsJsonObject("scatter");
            String part = name(spec.get("part").getAsString());
            String prefix = name(spec.get("prefix").getAsString());
            long first = spec.get("first").getAsBigDecimal().longValueExact();
            int limit = spec.get("limit").getAsBigDecimal().intValueExact();
            if (!roots.containsKey(part) || children.containsKey(part) || models.get(part).isEmpty()
                    || prefix.length() > 53 || first < 1 || first > 0xffffffffL
                    || limit < 1 || limit > MAX_SCATTER_INSTANCES || first + limit - 1 > 0xffffffffL)
                throw new IllegalArgumentException("scatter model");
            var template = parts.get(part);
            if ((template.cubes().size() + template.faces().size()) * limit > 2048)
                throw new IllegalArgumentException("scatter geometry budget");
            for (long index = first; index < first + limit; index++)
                if (models.containsKey(prefix + index)) throw new IllegalArgumentException("scatter part collision");
            var frequency = vector(spec.getAsJsonArray("frequency"), 3);
            var phase = vector(spec.getAsJsonArray("phase"), 3);
            for (float value : frequency)
                if (Math.abs(value) > 16) throw new IllegalArgumentException("scatter frequency");
            for (float value : phase)
                if (Math.abs(value) > 16) throw new IllegalArgumentException("scatter phase");
            scatter = new ScatterModel(part, prefix, first, limit, frequency, phase);
        }
        var parents = new HashMap<String, String>();
        parts.forEach((id, part) -> { if (part.parent() != null) parents.put(id, part.parent()); });
        var overlayAttachments = new HashMap<String, List<Attachment>>();
        if (json.has("overlay_attachments")) {
            var sets = json.getAsJsonObject("overlay_attachments").entrySet();
            if (sets.size() > 64) throw new IllegalArgumentException("attachment set count");
            for (var entry : sets) {
                var attachments = entry.getValue().getAsJsonArray();
                if (attachments.isEmpty() || attachments.size() > 8)
                    throw new IllegalArgumentException("attachment count");
                var parsed = new ArrayList<Attachment>();
                for (var value : attachments) {
                    var attachment = value.getAsJsonObject();
                    String bone = name(attachment.get("bone").getAsString());
                    if (!models.containsKey(bone)) throw new IllegalArgumentException("attachment bone");
                    var item = Identifier.parse(attachment.get("model").getAsString());
                    if (!item.getPath().startsWith("moddedmc/parts/"))
                        throw new IllegalArgumentException("attachment model must be a display part");
                    var translation = vector(attachment.getAsJsonArray("translation"), 3);
                    var rotation = vector(attachment.getAsJsonArray("rotation"), 3);
                    for (float axis : translation)
                        if (Math.abs(axis) > 4) throw new IllegalArgumentException("attachment translation");
                    for (float axis : rotation)
                        if (Math.abs(axis) > 360) throw new IllegalArgumentException("attachment rotation");
                    parsed.add(new Attachment(bone, item, translation, rotation));
                }
                overlayAttachments.put(name(entry.getKey()), List.copyOf(parsed));
            }
        }
        var ambient = json.has("ambient_particles")
                ? MobAmbientEmitter.parse(json.getAsJsonObject("ambient_particles"), parts.keySet()) : null;
        var overlays = textureKeys(json, textures, "overlay_textures");
        var overlayMode = MaterialMode.TRANSLUCENT;
        if (json.has("overlay_mode")) {
            var value = json.get("overlay_mode");
            if (overlays.isEmpty() || !value.isJsonPrimitive() || !value.getAsJsonPrimitive().isString())
                throw new IllegalArgumentException("overlay mode requires named textures and a string");
            overlayMode = switch (value.getAsString()) {
                case "translucent" -> MaterialMode.TRANSLUCENT;
                case "cutout" -> MaterialMode.CUTOUT;
                default -> throw new IllegalArgumentException("overlay mode");
            };
        }
        return new Definition(new NativeModel(root, models, animations, holdFinal, parents,
                BabyBoneScales.parse(json, models, scatter == null ? null : scatter.part()),
                RigCycles.parse(json, models.keySet(), scatter == null ? null : scatter.part()), loopDurations, clips), base,
                variants, healthVariants(json, variants), customDeathAnimation(json), deathYaw(json), overlays,
                scale, hidden, Map.copyOf(variantHidden), baseParts,
                java.util.Collections.unmodifiableMap(materials), scatter, Map.copyOf(overlayAttachments), shadowRadius, ambient,
                overlayMode, MobEquipmentAnchors.parse(json, models.keySet()));
    }

    /** A triangle is emitted as a quad with one degenerate edge in the native model pipeline. */
    private static ModelPart.Cube bakeFace(JsonArray face, Vector3f faceNormal) {
        if (face.size() != 3 && face.size() != 4) throw new IllegalArgumentException("face vertex count");
        var vertices = new ModelPart.Vertex[4];
        var min = new Vector3f(Float.POSITIVE_INFINITY);
        var max = new Vector3f(Float.NEGATIVE_INFINITY);
        for (int i = 0; i < face.size(); i++) {
            var v = vector(face.get(i).getAsJsonArray(), 5);
            vertices[i] = new ModelPart.Vertex(v[0], v[1], v[2], v[3], v[4]);
            var point = new Vector3f(v[0], v[1], v[2]);
            min.min(point);
            max.max(point);
        }
        if (face.size() == 3) vertices[3] = vertices[2];
        var a = vertices[0];
        var b = vertices[1];
        var c = vertices[2];
        var normal = new Vector3f(b.x() - a.x(), b.y() - a.y(), b.z() - a.z())
                .cross(c.x() - a.x(), c.y() - a.y(), c.z() - a.z());
        if (normal.lengthSquared() < 1e-10f) throw new IllegalArgumentException("degenerate face");
        if (faceNormal == null) normal.normalize();
        else normal.set(faceNormal);
        var cube = new ModelPart.Cube(0, 0, min.x, min.y, min.z,
                max.x - min.x, max.y - min.y, max.z - min.z, 0, 0, 0,
                false, 1, 1, Set.of(Direction.NORTH));
        cube.polygons[0] = new ModelPart.Polygon(vertices, normal);
        return cube;
    }

    private static List<String> readHidden(JsonArray values, Map<String, ModelPart> models) {
        if (values.size() > models.size()) throw new IllegalArgumentException("too many hidden parts");
        var hidden = new ArrayList<String>();
        for (var value : values) {
            var id = name(value.getAsString());
            if (!models.containsKey(id)) throw new IllegalArgumentException("unknown hidden part");
            hidden.add(id);
        }
        return List.copyOf(hidden);
    }

    public static final class NativeModel extends Model<Frame> {
        private final Map<String, ModelPart> parts;
        private final Map<String, List<Keyframe>> animations;
        private final Set<String> holdFinal;
        private final Map<String, Integer> loopDurations;
        private final List<BabyBoneScales> babyBoneScales;
        private final List<RigCycle> cycles;
        private final MobClips clips;
        private MobVertexWave vertexWave;
        private float waveTime;
        private ScatterModel scatterModel;
        private MobPresentation.ScatterFrame scatterFrame;
        private int renderedScatterCount;
        private final Map<String, String> parents;

        NativeModel(ModelPart root, Map<String, ModelPart> parts, Map<String, List<Keyframe>> animations,
                    Set<String> holdFinal, Map<String, String> parents) {
            this(root, parts, animations, holdFinal, parents, List.of());
        }

        NativeModel(ModelPart root, Map<String, ModelPart> parts, Map<String, List<Keyframe>> animations,
                    Set<String> holdFinal, Map<String, String> parents, List<BabyBoneScales> babyBoneScales) {
            this(root, parts, animations, holdFinal, parents, babyBoneScales, List.of());
        }

        NativeModel(ModelPart root, Map<String, ModelPart> parts, Map<String, List<Keyframe>> animations,
                    Set<String> holdFinal, Map<String, String> parents, List<BabyBoneScales> babyBoneScales,
                    List<RigCycle> cycles) {
            this(root, parts, animations, holdFinal, parents, babyBoneScales, cycles, Map.of());
        }

        NativeModel(ModelPart root, Map<String, ModelPart> parts, Map<String, List<Keyframe>> animations,
                    Set<String> holdFinal, Map<String, String> parents, List<BabyBoneScales> babyBoneScales,
                    List<RigCycle> cycles, Map<String, Integer> loopDurations) {
            this(root, parts, animations, holdFinal, parents, babyBoneScales, cycles, loopDurations, null);
        }

        NativeModel(ModelPart root, Map<String, ModelPart> parts, Map<String, List<Keyframe>> animations,
                    Set<String> holdFinal, Map<String, String> parents, List<BabyBoneScales> babyBoneScales,
                    List<RigCycle> cycles, Map<String, Integer> loopDurations, MobClips clips) {
            super(root, RenderTypes::entityCutout);
            this.parts = Map.copyOf(parts);
            this.animations = Map.copyOf(animations);
            this.holdFinal = Set.copyOf(holdFinal);
            this.loopDurations = Map.copyOf(loopDurations);
            this.babyBoneScales = List.copyOf(babyBoneScales);
            this.cycles = List.copyOf(cycles);
            this.parents = Map.copyOf(parents);
            this.clips = clips;
        }

        boolean applyBonePose(String bone, PoseStack pose) {
            var part = parts.get(bone);
            if (part == null || !part.visible) return false;
            String parent = parents.get(bone);
            if (parent != null && !applyBonePose(parent, pose)) return false;
            part.translateAndRotate(pose);
            return true;
        }

        private static float wrapAge(float age, int duration) {
            return Float.isFinite(age) && age >= 0 ? age % duration : 0f;
        }

        // Reduce the synchronized whole-tick age before converting it to float,
        // without changing Frame.age() (the cumulative elapsed pose clock).
        float cycleAge(String pose, long age, float delta) {
            var duration = loopDurations.get(pose);
            return duration == null ? Float.NaN : wrapAge(Math.max(0L, age) % duration + delta, duration);
        }

        private float animationAge(Frame frame) {
            var duration = loopDurations.get(frame.pose());
            if (duration == null) return frame.age();
            float age = Float.isNaN(frame.loopAge()) ? frame.age() : frame.loopAge();
            return wrapAge(age, duration);
        }

        /** Read-only sample of the exact timeline used by setupAnim for a submitted frame. */
        public record AnimationSample(int index, int duration, float progress, Float keyframeProgress) {}

        public AnimationSample animationSample(Frame frame) {
            var animation = animations.get(frame.pose());
            if (animation == null || animation.isEmpty()) return null;
            int duration = animation.stream().mapToInt(Keyframe::ticks).sum();
            float age = animationAge(frame);
            float progress = Math.clamp(age / duration, 0, 1);
            for (int index = 0; index < animation.size(); index++) {
                int ticks = animation.get(index).ticks();
                if (age < ticks) return new AnimationSample(index, duration, progress, Math.max(0, age) / ticks);
                age -= ticks;
            }
            return new AnimationSample(-1, duration, progress, null);
        }

        @Override public void setupAnim(Frame frame) {
            resetPose();
            var material = frame.definition().materials().get(frame.material());
            vertexWave = material == null ? null : material.vertexWave();
            waveTime = frame.gameTime();
            var draw = material == null ? frame.definition().baseParts() : material.parts();
            renderedScatterCount = 0;
            scatterModel = frame.definition().scatter();
            scatterFrame = frame.scatter();
            if (scatterModel == null || scatterFrame == null || !draw.contains(scatterModel.part())
                    || !scatterModel.part().equals(scatterFrame.current().part())
                    || scatterModel.first() != scatterFrame.current().first()) scatterFrame = null;
            parts.forEach((name, part) -> {
                part.visible = true;
                part.skipDraw = !draw.contains(name);
            });
            for (var id : frame.definition().hidden()) parts.get(id).visible = false;
            for (var id : frame.definition().variantHidden().getOrDefault(frame.variant(), List.of())) {
                parts.get(id).visible = false;
            }
            if (clips != null) clips.apply(frame);
            applyAnimation(frame);
            RigCycles.apply(cycles, parts, frame.entityAge(), frame.walk(), frame.speed());
            if (frame.baby()) for (var scale : babyBoneScales) scale.apply();
            frame.parts().forEach((name, sample) -> {
                var part = parts.get(name);
                if (part == null) return;
                part.visible = sample.visible();
                part.x += sample.translation().x();
                part.y += sample.translation().y();
                part.z += sample.translation().z();
                part.xRot += sample.rotation().x();
                part.yRot += sample.rotation().y();
                part.zRot += sample.rotation().z();
                part.xScale *= sample.scale().x();
                part.yScale *= sample.scale().y();
                part.zScale *= sample.scale().z();
            });
        }

        public VertexConsumer waveVertices(VertexConsumer vertices) {
            return vertexWave == null ? vertices : vertexWave.wrap(vertices, waveTime);
        }

        public boolean hasVertexWave() {
            return vertexWave != null;
        }

        /** The same root leaf geometry is reused for every scatter instance, including material passes. */
        public void renderParts(ModelPart root, PoseStack pose, VertexConsumer vertices,
                                int light, int overlay, int color) {
            renderedScatterCount = 0;
            vertices = waveVertices(vertices);
            root.render(pose, vertices, light, overlay, color);
            if (scatterFrame == null) return;
            var scatter = scatterFrame.current();
            var template = parts.get(scatterModel.part());
            if (!template.visible || template.skipDraw) return;
            var original = template.storePose();
            boolean visible = template.visible, skipDraw = template.skipDraw;
            var initial = template.getInitialPose();
            var sample = new float[6];
            var scratch = new float[6];
            int count = (int) Math.min(scatter.last() - scatter.first() + 1, scatterModel.limit());
            try {
                template.visible = true;
                template.skipDraw = false;
                for (int i = 0; i < count; i++) {
                    long index = scatter.first() + i;
                    scatterFrame.sample(index, scatterModel.frequency(), scatterModel.phase(), sample, scratch);
                    template.loadPose(initial);
                    template.x += sample[0];
                    template.y += sample[1];
                    template.z += sample[2];
                    template.xScale *= sample[3];
                    template.yScale *= sample[4];
                    template.zScale *= sample[5];
                    template.render(pose, vertices, light, overlay, color);
                    renderedScatterCount++;
                }
            } finally {
                template.loadPose(original);
                template.visible = visible;
                template.skipDraw = skipDraw;
            }
        }

        /** Observed only after the actual render pass; never allocates names on the render path. */
        public List<String> renderedScatterParts() {
            if (renderedScatterCount == 0 || scatterFrame == null) return List.of();
            var result = new ArrayList<String>(renderedScatterCount);
            for (int i = 0; i < renderedScatterCount; i++)
                result.add(scatterModel.prefix() + (scatterFrame.current().first() + i));
            return result;
        }

        public long declaredScatterCount() {
            if (scatterFrame == null) return 0;
            return scatterFrame.current().last() - scatterFrame.current().first() + 1;
        }

        private void applyAnimation(Frame frame) {
            var animation = animations.get(frame.pose());
            if (animation == null) return;
            List<Transform> previous = loopDurations.containsKey(frame.pose())
                    ? animation.getLast().transforms() : List.of();
            float age = animationAge(frame);
            for (var keyframe : animation) {
                if (age < keyframe.ticks()) {
                    float t = (float) Math.sin(Math.PI * 0.5 * Math.max(0, age) / keyframe.ticks());
                    apply(previous, 1 - t);
                    apply(keyframe.transforms(), t);
                    return;
                }
                age -= keyframe.ticks();
                previous = keyframe.transforms();
            }
            if (holdFinal.contains(frame.pose())) apply(previous, 1);
        }

        private void apply(List<Transform> transforms, float weight) {
            for (var transform : transforms) {
                var part = parts.get(transform.part());
                var value = transform.value();
                switch (transform.operation()) {
                    case ROTATE -> {
                        part.xRot += value[0] * weight;
                        part.yRot += value[1] * weight;
                        part.zRot += value[2] * weight;
                    }
                    case MOVE -> {
                        part.x += value[0] * weight;
                        part.y += value[1] * weight;
                        part.z += value[2] * weight;
                    }
                    case SCALE -> {
                        part.xScale += (value[0] - 1) * weight;
                        part.yScale += (value[1] - 1) * weight;
                        part.zScale += (value[2] - 1) * weight;
                    }
                }
            }
        }
    }
}
