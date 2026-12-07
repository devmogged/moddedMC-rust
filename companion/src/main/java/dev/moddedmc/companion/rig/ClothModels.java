package dev.moddedmc.companion.rig;

import com.google.gson.JsonElement;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.joml.Vector3fc;

/** Pack-defined part poses and UV windows rendered with the fitted vanilla banner's patterns. */
final class ClothModels {
    private static Map<Identifier, Model> models = Map.of();

    private ClothModels() {}

    private record Panel(boolean xPlane, float plane, float left, float top, float width, float height,
                         float u, float v, int firstStage) {
        private static final Codec<Panel> CODEC = RecordCodecBuilder.create(instance -> instance.group(
                Codec.BOOL.fieldOf("x_plane").forGetter(Panel::xPlane),
                Codec.floatRange(-256, 256).fieldOf("plane").forGetter(Panel::plane),
                Codec.floatRange(-256, 256).fieldOf("left").forGetter(Panel::left),
                Codec.floatRange(-256, 256).fieldOf("top").forGetter(Panel::top),
                Codec.floatRange(0.01f, 20.01f).fieldOf("width").forGetter(Panel::width),
                Codec.floatRange(0.01f, 40.01f).fieldOf("height").forGetter(Panel::height),
                Codec.floatRange(0, 1).fieldOf("u").forGetter(Panel::u),
                Codec.floatRange(0, 1).fieldOf("v").forGetter(Panel::v),
                Codec.intRange(0, 4).fieldOf("first_stage").forGetter(Panel::firstStage)
        ).apply(instance, Panel::new));

        PatternedCloth.Strip transform(Matrix4f pose) {
            float u0 = xPlane ? u : 1 - u;
            float u1 = xPlane ? u + width / 20 : 1 - u - width / 20;
            float v1 = v + height / 40;
            var normal = pose.transformDirection(new Vector3f(xPlane ? 1 : 0, 0, xPlane ? 0 : 1)).normalize();
            return new PatternedCloth.Strip(
                    vertex(pose, left, top, u0, v), vertex(pose, left, top + height, u0, v1),
                    vertex(pose, left + width, top + height, u1, v1), vertex(pose, left + width, top, u1, v),
                    normal.x, normal.y, normal.z, !xPlane, 1.3f * 0.05f / 16);
        }

        private PatternedCloth.Point vertex(Matrix4f pose, float across, float down, float u, float v) {
            var position = new Vector3f(xPlane ? plane : across, down, xPlane ? across : plane).div(16);
            pose.transformPosition(position);
            return new PatternedCloth.Point(position.x, position.y, position.z, u, v);
        }
    }

    private record Part(int parent, Vector3fc offset, Vector3fc rotation, boolean windPivot, float bendWeight,
                        Optional<Panel> strip) {
        private static final Codec<Part> CODEC = RecordCodecBuilder.create(instance -> instance.group(
                Codec.intRange(-1, 127).fieldOf("parent").forGetter(Part::parent),
                ExtraCodecs.VECTOR3F.fieldOf("offset").forGetter(Part::offset),
                ExtraCodecs.VECTOR3F.fieldOf("rotation").forGetter(Part::rotation),
                Codec.BOOL.optionalFieldOf("wind_pivot", false).forGetter(Part::windPivot),
                Codec.floatRange(0, 1).optionalFieldOf("bend_weight", 0f).forGetter(Part::bendWeight),
                Panel.CODEC.optionalFieldOf("strip").forGetter(Part::strip)
        ).apply(instance, Part::new));
    }

    record Model(int version, String id, float yOffset, List<Part> parts) {
        private static final Codec<Model> CODEC = RecordCodecBuilder.create(instance -> instance.group(
                Codec.intRange(1, 1).fieldOf("version").forGetter(Model::version),
                Codec.STRING.fieldOf("id").forGetter(Model::id),
                Codec.floatRange(-8, 8).fieldOf("y_offset").forGetter(Model::yOffset),
                Part.CODEC.listOf(1, 128).fieldOf("parts").forGetter(Model::parts)
        ).apply(instance, Model::new));
    }

    static Model parse(JsonElement json) {
        var model = Model.CODEC.parse(JsonOps.INSTANCE, json).getOrThrow();
        for (int i = 0; i < model.parts().size(); i++) {
            var part = model.parts().get(i);
            if (part.parent() >= i || !part.offset().isFinite() || !part.rotation().isFinite()) {
                throw new IllegalArgumentException("Invalid cloth part pose");
            }
        }
        return model;
    }

    static void install(Map<Identifier, Model> definitions) {
        models = Map.copyOf(definitions);
    }

    static List<PatternedCloth.Strip> strips(Identifier id, int stage, float windYaw, float bend) {
        var model = models.get(id);
        if (model == null) return null;
        var base = new Matrix4f().translation(0, model.yOffset(), 0)
                .rotateY((float) (-Math.PI / 2)).scale(-1.3f, -1.3f, 1.3f);
        var poses = new Matrix4f[model.parts().size()];
        var strips = new ArrayList<PatternedCloth.Strip>();
        for (int i = 0; i < poses.length; i++) {
            var part = model.parts().get(i);
            var offset = part.offset();
            var rotation = part.rotation();
            var pose = new Matrix4f(part.parent() < 0 ? base : poses[part.parent()])
                    .translate(offset.x() / 16, offset.y() / 16, offset.z() / 16)
                    .rotateZYX(rotation.z(), part.windPivot() ? windYaw : rotation.y(),
                            part.bendWeight() == 0 ? rotation.x() : bend * part.bendWeight());
            poses[i] = pose;
            part.strip().filter(strip -> stage >= strip.firstStage())
                    .ifPresent(strip -> strips.add(strip.transform(pose)));
        }
        return strips;
    }
}
