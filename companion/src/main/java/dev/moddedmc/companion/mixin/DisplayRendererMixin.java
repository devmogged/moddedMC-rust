package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.DisplayVisibility;
import dev.moddedmc.companion.rig.DisplayRigs;
import dev.moddedmc.companion.rig.DisplayMeshes;
import dev.moddedmc.companion.rig.ArcFrames;
import dev.moddedmc.companion.rig.FluidBoxes;
import dev.moddedmc.companion.rig.PatternedCloth;
import dev.moddedmc.companion.rig.RigFrame;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.DisplayRenderer;
import net.minecraft.client.renderer.entity.state.DisplayEntityRenderState;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.Direction;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.entity.Display;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(DisplayRenderer.class)
abstract class DisplayRendererMixin {
    @Unique
    private static final boolean moddedmc$hasGeckoLib = FabricLoader.getInstance().isModLoaded("geckolib");

    @Shadow
    protected abstract void submitInner(
            DisplayEntityRenderState state, PoseStack pose, SubmitNodeCollector collector, int light, float progress);

    @Inject(method = "extractRenderState(Lnet/minecraft/world/entity/Display;Lnet/minecraft/client/renderer/entity/state/DisplayEntityRenderState;F)V",
            at = @At("TAIL"))
    private void moddedmc$extractRig(Display entity, DisplayEntityRenderState state, float delta, CallbackInfo ci) {
        if (entity instanceof Display.BlockDisplay block) {
            var blockState = block.blockRenderState();
            ((RigFrame.Holder) state).moddedmc$rigFrame(blockState != null && Companion.hidesDisplay(blockState.blockState())
                    ? DisplayVisibility.HIDDEN : null);
        }
        if (entity instanceof Display.ItemDisplay item) {
            var itemState = item.itemRenderState();
            if (itemState != null) {
                if (Companion.hidesDisplay(itemState.itemStack())) {
                    ((RigFrame.Holder) state).moddedmc$rigFrame(DisplayVisibility.HIDDEN);
                    return;
                }
                var custom = itemState.itemStack().get(DataComponents.CUSTOM_DATA);
                var tag = custom == null ? null : custom.copyTag();
                if (tag != null && tag.getBooleanOr("moddedmc:display_light_exterior", false)) {
                    // A bounded static overlay replaces the visible block
                    // surfaces. Sample actual neighboring light, rather than
                    // the interior of its opaque wire carrier.
                    int light = state.lightCoords;
                    for (Direction side : Direction.values()) {
                        var neighbor = item.blockPosition().relative(side);
                        if (!item.level().hasChunkAt(neighbor)) continue;
                        light = LightCoordsUtil.max(light,
                            LightCoordsUtil.getLightCoords(item.level(), neighbor));
                    }
                    state.lightCoords = light;
                } else if (tag != null && tag.getBooleanOr("moddedmc:display_light_above", false)) {
                    // Open vessels represented by opaque wire carriers receive the
                    // illumination of the air above, not the carrier interior.
                    var opening = item.blockPosition().above();
                    int light = LightCoordsUtil.getLightCoords(item.level(), opening);
                    // A machine over the opening may also be represented by an
                    // opaque carrier. Include light entering from the four
                    // sides, attenuated by one block, rather than making the
                    // ingredients black under a mixer or press.
                    for (Direction side : Direction.Plane.HORIZONTAL) {
                        var neighbor = opening.relative(side);
                        if (!item.level().hasChunkAt(neighbor)) continue;
                        int adjacent = LightCoordsUtil.getLightCoords(item.level(), neighbor);
                        int incoming = LightCoordsUtil.pack(
                            Math.max(0, LightCoordsUtil.block(adjacent) - 1),
                            Math.max(0, LightCoordsUtil.sky(adjacent) - 1));
                        light = LightCoordsUtil.max(light, incoming);
                    }
                    state.lightCoords = light;
                }
            }
            RigFrame frame = ArcFrames.extract(item, delta);
            if (frame == null) frame = FluidBoxes.extract(item, state.lightCoords);
            if (frame == null) frame = PatternedCloth.extract(item, state.lightCoords, delta);
            if (frame == null) frame = DisplayMeshes.extract(item, state.lightCoords, delta);
            if (frame == null && moddedmc$hasGeckoLib) {
                frame = DisplayRigs.extract(item, state.lightCoords, delta);
            }
            ((RigFrame.Holder) state).moddedmc$rigFrame(frame);
        }
    }

    @Redirect(method = "submit(Lnet/minecraft/client/renderer/entity/state/DisplayEntityRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V",
            at = @At(value = "INVOKE", target = "Lnet/minecraft/client/renderer/entity/DisplayRenderer;submitInner(Lnet/minecraft/client/renderer/entity/state/DisplayEntityRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;IF)V"))
    private void moddedmc$submitRig(
            DisplayRenderer<?, ?, ?> renderer, DisplayEntityRenderState state, PoseStack pose,
            SubmitNodeCollector collector, int light, float progress, DisplayEntityRenderState outerState,
            PoseStack outerPose, SubmitNodeCollector outerCollector, CameraRenderState camera) {
        RigFrame frame = ((RigFrame.Holder) state).moddedmc$rigFrame();
        if (frame == null) {
            submitInner(state, pose, collector, light, progress);
        } else {
            frame.submit(pose, collector, camera);
        }
    }
}
