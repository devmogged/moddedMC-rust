package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.DisplayVisibility;
import dev.moddedmc.companion.TinyPotatoArt;
import dev.moddedmc.companion.rig.DisplayRigs;
import dev.moddedmc.companion.rig.DisplayMeshes;
import dev.moddedmc.companion.rig.ArcFrames;
import dev.moddedmc.companion.rig.FluidBoxes;
import dev.moddedmc.companion.rig.PatternedCloth;
import dev.moddedmc.companion.rig.RigFrame;
import net.fabricmc.loader.api.FabricLoader;
import java.util.WeakHashMap;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.DisplayRenderer;
import net.minecraft.client.renderer.entity.state.DisplayEntityRenderState;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.Direction;
import net.minecraft.network.chat.Component;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.entity.Display;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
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
    @Unique private final WeakHashMap<DisplayEntityRenderState, Component> moddedmc$potatoLabels = new WeakHashMap<>();

    @Shadow
    protected abstract void submitInner(
            DisplayEntityRenderState state, PoseStack pose, SubmitNodeCollector collector, int light, float progress);

    @Inject(method = "extractRenderState(Lnet/minecraft/world/entity/Display;Lnet/minecraft/client/renderer/entity/state/DisplayEntityRenderState;F)V",
            at = @At("TAIL"))
    private void moddedmc$extractRig(Display entity, DisplayEntityRenderState state, float delta, CallbackInfo ci) {
        moddedmc$potatoLabels.remove(state);
        if (entity instanceof Display.ItemDisplay item) {
            var itemState = item.itemRenderState();
            if (itemState != null) {
                if (Companion.hidesDisplay(itemState.itemStack())) {
                    ((RigFrame.Holder) state).moddedmc$rigFrame(DisplayVisibility.HIDDEN);
                    return;
                }
                var custom = itemState.itemStack().get(DataComponents.CUSTOM_DATA);
                var tag = custom == null ? null : custom.copyTag();
                var lightOffset = tag == null ? null : tag.getIntArray("moddedmc:display_light_offset").orElse(null);
                if (lightOffset != null && lightOffset.length == 3
                        && Math.abs((long) lightOffset[0]) <= 1024
                        && Math.abs((long) lightOffset[1]) <= 1024
                        && Math.abs((long) lightOffset[2]) <= 1024) {
                    // Transformed parts can share an owner cell but need light at their own geometry.
                    var sample = item.blockPosition().offset(lightOffset[0], lightOffset[1], lightOffset[2]);
                    if (item.level().hasChunkAt(sample)) {
                        state.lightCoords = LightCoordsUtil.getLightCoords(item.level(), sample);
                    }
                } else if (tag != null && tag.getBooleanOr("moddedmc:display_light_exterior", false)) {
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
                if (TinyPotatoArt.isLabel(itemState.itemStack())) {
                    var client = Minecraft.getInstance();
                    var name = itemState.itemStack().get(DataComponents.CUSTOM_NAME);
                    if (name != null && !client.gui.hud.isHidden()
                            && client.hitResult instanceof BlockHitResult hit
                            && hit.getType() == HitResult.Type.BLOCK
                            && hit.getBlockPos().equals(item.blockPosition())) {
                        moddedmc$potatoLabels.put(state, name);
                    }
                    ((RigFrame.Holder) state).moddedmc$rigFrame(DisplayVisibility.HIDDEN);
                    return;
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

    @Inject(method = "submit(Lnet/minecraft/client/renderer/entity/state/DisplayEntityRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V", at = @At("TAIL"))
    private void moddedmc$submitPotatoLabel(DisplayEntityRenderState state, PoseStack pose,
            SubmitNodeCollector collector, CameraRenderState camera, CallbackInfo ci) {
        var name = moddedmc$potatoLabels.get(state);
        if (name == null) return;
        var client = Minecraft.getInstance();
        int background = (int) (client.options.getBackgroundOpacity(0.25f) * 255f) << 24;
        pose.pushPose();
        pose.translate(0.0, 0.4, 0.0);
        pose.rotate(camera.orientation);
        float scale = 0.016666668f * 1.6f;
        // 26.3's camera-facing text uses positive X and negative Y (see
        // SubmitNodeCollection.submitNameTag). The old double-negative
        // transform submits text facing away from the camera.
        pose.scale(scale, -scale, scale);
        moddedmc$labelLine(name, pose, collector, state.lightCoords, background, Font.DisplayMode.NORMAL);
        var subtitle = TinyPotatoArt.subtitle(name);
        if (subtitle != null) {
            pose.translate(0.0, 14.0, 0.0);
            moddedmc$labelLine(subtitle, pose, collector, state.lightCoords, background, Font.DisplayMode.SEE_THROUGH);
        }
        pose.popPose();
    }

    @Unique
    private static void moddedmc$labelLine(Component text, PoseStack pose, SubmitNodeCollector collector,
            int light, int background, Font.DisplayMode foreground) {
        float x = -Minecraft.getInstance().font.width(text.getString()) / 2.0f;
        var ordered = text.getVisualOrderText();
        collector.submitText(pose, x, 0, ordered, false, Font.DisplayMode.SEE_THROUGH, light, 0x20FFFFFF, background, 0);
        collector.submitText(pose, x, 0, ordered, false, foreground, light, 0xFFFFFFFF, 0, 0);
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
