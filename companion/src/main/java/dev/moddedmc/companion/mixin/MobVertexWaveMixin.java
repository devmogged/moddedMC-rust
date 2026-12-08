package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import dev.moddedmc.companion.MobModels;
import net.minecraft.client.model.Model;
import net.minecraft.client.model.geom.ModelPart;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

@Mixin(Model.class)
abstract class MobVertexWaveMixin {
    @Redirect(method = "renderToBuffer", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/model/geom/ModelPart;render(Lcom/mojang/blaze3d/vertex/PoseStack;Lcom/mojang/blaze3d/vertex/VertexConsumer;III)V"))
    private void moddedmc$renderParts(ModelPart root, PoseStack pose, VertexConsumer vertices,
                                     int light, int overlay, int color) {
        if ((Object) this instanceof MobModels.NativeModel model)
            model.renderParts(root, pose, vertices, light, overlay, color);
        else root.render(pose, vertices, light, overlay, color);
    }
}
