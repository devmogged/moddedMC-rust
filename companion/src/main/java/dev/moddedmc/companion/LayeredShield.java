package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.serialization.MapCodec;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.special.SpecialModelRenderer;
import net.minecraft.core.component.DataComponentMap;
import net.minecraft.util.ExtraCodecs;
import net.minecraft.world.item.ItemStack;
import org.joml.Vector3fc;
import org.slf4j.LoggerFactory;

import java.util.function.Consumer;

public record LayeredShield(ModelPart root, LayeredModel.Surfaces surfaces)
        implements SpecialModelRenderer<DataComponentMap> {
    @Override
    public DataComponentMap extractArgument(ItemStack stack) {
        return stack.immutableComponents();
    }

    @Override
    public void getExtents(Consumer<Vector3fc> output) {
        var pose = new PoseStack();
        pose.scale(1, -1, -1);
        root.getExtentsForGui(pose, output);
    }

    @Override
    public void submit(DataComponentMap stack, PoseStack pose, SubmitNodeCollector collector,
                       int light, int overlay, boolean foil, int outline) {
        var components = stack == null ? DataComponentMap.EMPTY : stack;
        pose.pushPose();
        pose.scale(1, -1, -1);
        surfaces.submit(root.getChild("handle"), false, components, pose, collector, light, overlay);
        surfaces.submit(root.getChild("plate"), true, components, pose, collector, light, overlay);
        pose.popPose();
    }

    public record Unbaked(JsonElement definition) implements SpecialModelRenderer.Unbaked<DataComponentMap> {
        public static final MapCodec<Unbaked> CODEC =
                ExtraCodecs.JSON.fieldOf("definition").xmap(Unbaked::new, Unbaked::definition);

        @Override
        public LayeredShield bake(BakingContext context) {
            try {
                var json = definition.getAsJsonObject();
                var model = LayeredModel.bake(json.getAsJsonObject("mesh"));
                if (!model.hasChild("handle") || !model.hasChild("plate")) {
                    throw new IllegalArgumentException("shield mesh needs handle and plate parts");
                }
                return new LayeredShield(model, LayeredModel.Surfaces.read(json));
            } catch (RuntimeException e) {
                LoggerFactory.getLogger("moddedmc").warn("Invalid layered shield model", e);
                return null;
            }
        }

        @Override
        public MapCodec<Unbaked> type() {
            return CODEC;
        }
    }
}
