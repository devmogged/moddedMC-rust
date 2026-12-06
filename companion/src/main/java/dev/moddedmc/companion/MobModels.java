package dev.moddedmc.companion;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.model.Model;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.model.geom.PartPose;
import net.minecraft.client.model.geom.builders.CubeDeformation;
import net.minecraft.client.model.geom.builders.CubeListBuilder;
import net.minecraft.client.model.geom.builders.LayerDefinition;
import net.minecraft.client.model.geom.builders.MeshDefinition;
import net.minecraft.client.model.geom.builders.PartDefinition;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import org.slf4j.LoggerFactory;

/** Pack-provided native model parts. Invalid or unavailable data leaves the carrier renderer intact. */
public final class MobModels {
    private static final String PREFIX = "moddedmc/mob_models/";
    private static final int MAX_PARTS = 256;
    private static volatile Map<Identifier, Definition> definitions = Map.of();

    public interface Holder {
        Frame moddedmc$mobFrame();
        void moddedmc$mobFrame(Frame frame);
    }

    public interface ProjectileHolder {
        ProjectileFrame moddedmc$projectileFrame();
        void moddedmc$projectileFrame(ProjectileFrame frame);
    }

    public record ProjectileFrame(Frame model, float yaw, float pitch) {}

    public record Frame(Definition definition, Identifier texture, Identifier overlay, String pose, float age,
                        float walk, float speed, float headYaw, float headPitch, boolean baby,
                        Identifier kind, String variant) {}
    private enum Operation { ROTATE, MOVE, SCALE }
    private record Transform(String part, Operation operation, float[] value) {}
    private record Keyframe(int ticks, List<Transform> transforms) {}
    private record Part(String parent, float[] pivot, float[] rotation, JsonArray cubes) {}
    public record Definition(NativeModel model, Identifier texture, Map<String, Identifier> variants,
                             Map<String, Identifier> overlays,
                             float scale, List<String> hidden, Map<String, List<String>> variantHidden) {}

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
                        && definition.variants().values().stream().allMatch(texture -> manager.getResource(texture).isPresent())) {
                    next.put(kind, definition);
                }
            } catch (Exception error) {
                LoggerFactory.getLogger("moddedmc").warn("Invalid mob model {}", id, error);
            }
        }
        definitions = Map.copyOf(next);
    }

    public static Frame frame(MobPresentation.State presentation, LivingEntityRenderState state, float delta) {
        if (presentation == null || !Companion.negotiated()) return null;
        var definition = definitions.get(presentation.kind());
        if (definition == null) return null;
        var texture = definition.variants().getOrDefault(presentation.variant(), definition.texture());
        return new Frame(definition, texture, definition.overlays().get(presentation.overlay()),
                presentation.pose(), presentation.age() + delta,
                state.walkAnimationPos, state.walkAnimationSpeed, state.yRot, state.xRot, state.isBaby,
                presentation.kind(), presentation.variant());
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
                0, 0, 0, 0, false, presentation.kind(), presentation.variant());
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
        var parts = new LinkedHashMap<String, Part>();
        var entries = json.getAsJsonArray("parts");
        if (entries.isEmpty() || entries.size() > MAX_PARTS) throw new IllegalArgumentException("part count");
        int cubes = 0;
        for (var value : entries) {
            var part = value.getAsJsonObject();
            var id = name(part.get("name").getAsString());
            var parent = part.has("parent") ? name(part.get("parent").getAsString()) : null;
            var boxes = part.getAsJsonArray("cubes");
            cubes += boxes.size();
            if (cubes > 2048 || parts.put(id, new Part(parent, vector(part.getAsJsonArray("pivot"), 3),
                    vector(part.getAsJsonArray("rotation"), 3), boxes)) != null)
                throw new IllegalArgumentException("duplicate part or cube limit");
        }
        var mesh = new MeshDefinition();
        var baked = new HashMap<String, PartDefinition>();
        for (int i = 0; i < parts.size(); i++) {
            int before = baked.size();
            for (var entry : parts.entrySet()) {
                var id = entry.getKey();
                var part = entry.getValue();
                if (baked.containsKey(id) || part.parent() != null && !baked.containsKey(part.parent())) continue;
                var parent = part.parent() == null ? mesh.getRoot() : baked.get(part.parent());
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
                var p = part.pivot();
                var r = part.rotation();
                baked.put(id, parent.addOrReplaceChild(id, builder,
                        PartPose.offsetAndRotation(p[0], p[1], p[2], r[0], r[1], r[2])));
            }
            if (baked.size() == parts.size()) break;
            if (baked.size() == before) throw new IllegalArgumentException("unknown or cyclic parent");
        }
        var root = LayerDefinition.create(mesh, (int) dimensions[0], (int) dimensions[1]).bakeRoot();
        var models = new HashMap<String, ModelPart>();
        for (var id : parts.keySet()) {
            var ancestry = new ArrayList<String>();
            for (String current = id; current != null; current = parts.get(current).parent())
                ancestry.add(current);
            var part = root;
            for (int i = ancestry.size() - 1; i >= 0; i--) part = part.getChild(ancestry.get(i));
            models.put(id, part);
        }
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
        return new Definition(new NativeModel(root, models, animations, holdFinal), base,
                textureKeys(json, textures, "variant_textures"), textureKeys(json, textures, "overlay_textures"),
                scale, hidden, Map.copyOf(variantHidden));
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

        NativeModel(ModelPart root, Map<String, ModelPart> parts, Map<String, List<Keyframe>> animations,
                    Set<String> holdFinal) {
            super(root, RenderTypes::entityCutout);
            this.parts = Map.copyOf(parts);
            this.animations = Map.copyOf(animations);
            this.holdFinal = Set.copyOf(holdFinal);
        }

        /** Read-only sample of the exact timeline used by setupAnim for a submitted frame. */
        public record AnimationSample(int index, int duration, float progress, Float keyframeProgress) {}

        public AnimationSample animationSample(Frame frame) {
            var animation = animations.get(frame.pose());
            if (animation == null || animation.isEmpty()) return null;
            int duration = animation.stream().mapToInt(Keyframe::ticks).sum();
            float progress = Math.clamp(frame.age() / duration, 0, 1);
            float age = frame.age();
            for (int index = 0; index < animation.size(); index++) {
                int ticks = animation.get(index).ticks();
                if (age < ticks) return new AnimationSample(index, duration, progress, Math.max(0, age) / ticks);
                age -= ticks;
            }
            return new AnimationSample(-1, duration, progress, null);
        }

        @Override public void setupAnim(Frame frame) {
            resetPose();
            parts.values().forEach(part -> part.visible = true);
            for (var id : frame.definition().hidden()) parts.get(id).visible = false;
            for (var id : frame.definition().variantHidden().getOrDefault(frame.variant(), List.of())) {
                parts.get(id).visible = false;
            }
            var animation = animations.get(frame.pose());
            if (animation == null) return;
            List<Transform> previous = List.of();
            float age = frame.age();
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
