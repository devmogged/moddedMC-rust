package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.MovingChestRenderState;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.blockentity.PistonHeadRenderer;
import net.minecraft.client.renderer.blockentity.state.PistonHeadRenderState;
import net.minecraft.client.renderer.feature.ModelFeatureRenderer.CrumblingOverlay;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.world.level.block.ChestBlock;
import net.minecraft.world.level.block.piston.PistonMovingBlockEntity;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(PistonHeadRenderer.class)
abstract class MovingChestRendererMixin {
    @Inject(method = "createRenderState()Lnet/minecraft/client/renderer/blockentity/state/PistonHeadRenderState;",
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$createState(CallbackInfoReturnable<PistonHeadRenderState> result) {
        result.setReturnValue(new MovingChestRenderState());
    }

    @Inject(method = "extractRenderState(Lnet/minecraft/world/level/block/piston/PistonMovingBlockEntity;Lnet/minecraft/client/renderer/blockentity/state/PistonHeadRenderState;FLnet/minecraft/world/phys/Vec3;Lnet/minecraft/client/renderer/feature/ModelFeatureRenderer$CrumblingOverlay;)V",
            at = @At("TAIL"))
    private void moddedmc$extractChest(PistonMovingBlockEntity piston, PistonHeadRenderState state,
            float delta, Vec3 camera, CrumblingOverlay crumbling, CallbackInfo ci) {
        if (!(state instanceof MovingChestRenderState moving)) return;
        moving.chest = null;
        var blockState = piston.getMovedState();
        var level = piston.getLevel();
        if (level == null || piston.isSourcePiston() || !(blockState.getBlock() instanceof ChestBlock chest)) return;

        // The saved moving state supplies the chest's facing and shape.
        var visual = chest.newBlockEntity(piston.getBlockPos(), blockState);
        if (visual == null) return;
        visual.setLevel(level);
        moving.chest = Minecraft.getInstance().getBlockEntityRenderDispatcher()
                .tryExtractRenderState(visual, delta, crumbling, false);
    }

    @Inject(method = "submit(Lnet/minecraft/client/renderer/blockentity/state/PistonHeadRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V",
            at = @At("HEAD"))
    private void moddedmc$submitChest(PistonHeadRenderState state, PoseStack pose,
            SubmitNodeCollector collector, CameraRenderState camera, CallbackInfo ci) {
        if (!(state instanceof MovingChestRenderState moving) || moving.chest == null) return;

        pose.pushPose();
        pose.translate(state.xOffset, state.yOffset, state.zOffset);
        Minecraft.getInstance().getBlockEntityRenderDispatcher().submit(moving.chest, pose, collector, camera);
        pose.popPose();
    }
}
