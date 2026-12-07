package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import com.llamalad7.mixinextras.sugar.Local;
import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.ChestMaterials;
import dev.moddedmc.companion.Companion;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.model.Model;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.blockentity.ChestRenderer;
import net.minecraft.client.renderer.blockentity.state.ChestRenderState;
import net.minecraft.client.renderer.feature.ModelFeatureRenderer.CrumblingOverlay;
import net.minecraft.client.resources.model.sprite.SpriteId;
import net.minecraft.client.resources.model.sprite.SpriteGetter;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ChestRenderer.class)
abstract class ChestMaterialMixin {
    @Inject(method = "createRenderState()Lnet/minecraft/client/renderer/blockentity/state/ChestRenderState;",
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$createState(CallbackInfoReturnable<ChestRenderState> result) {
        result.setReturnValue(new ChestMaterials.RenderState());
    }

    @Inject(method = "extractRenderState(Lnet/minecraft/world/level/block/entity/BlockEntity;Lnet/minecraft/client/renderer/blockentity/state/ChestRenderState;FLnet/minecraft/world/phys/Vec3;Lnet/minecraft/client/renderer/feature/ModelFeatureRenderer$CrumblingOverlay;)V",
            at = @At("TAIL"))
    private void moddedmc$material(BlockEntity chest, ChestRenderState state, float delta,
            Vec3 camera, CrumblingOverlay crumbling, CallbackInfo ci) {
        if (state instanceof ChestMaterials.RenderState render) {
            render.variant = chest.getLevel() instanceof ClientLevel level
                    ? Companion.chestMaterial(level, chest.getBlockPos(), state.type) : null;
            render.tint = -1;
        }
    }

    @ModifyExpressionValue(method = "submit(Lnet/minecraft/client/renderer/blockentity/state/ChestRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V",
            at = @At(value = "INVOKE", target = "Lnet/minecraft/client/renderer/Sheets;chooseSprite(Lnet/minecraft/client/renderer/blockentity/state/ChestRenderState$ChestMaterialType;Lnet/minecraft/world/level/block/state/properties/ChestType;)Lnet/minecraft/client/resources/model/sprite/SpriteId;"))
    private SpriteId moddedmc$variant(SpriteId original, @Local(argsOnly = true) ChestRenderState state) {
        return state instanceof ChestMaterials.RenderState render && render.variant != null
                ? render.variant : original;
    }

    @WrapOperation(method = "submit(Lnet/minecraft/client/renderer/blockentity/state/ChestRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V",
            at = @At(value = "INVOKE", target = "Lnet/minecraft/client/renderer/SubmitNodeCollector;submitModel(Lnet/minecraft/client/model/Model;Ljava/lang/Object;Lcom/mojang/blaze3d/vertex/PoseStack;IIILnet/minecraft/client/resources/model/sprite/SpriteId;Lnet/minecraft/client/resources/model/sprite/SpriteGetter;I)V"))
    private void moddedmc$claimColor(SubmitNodeCollector collector, Model<?> model, Object animation,
            PoseStack poses, int light, int overlay, int color, SpriteId sprite, SpriteGetter sprites,
            int outline, Operation<Void> original, @Local(argsOnly = true) ChestRenderState state) {
        int tint = state instanceof ChestMaterials.RenderState render && render.tint != -1
                ? render.tint : color;
        original.call(collector, model, animation, poses, light, overlay, tint, sprite, sprites, outline);
    }
}
