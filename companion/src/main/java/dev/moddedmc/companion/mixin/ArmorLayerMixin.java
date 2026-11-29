package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.ArmorCatalog;
import dev.moddedmc.companion.ArmorRigs;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.model.HumanoidModel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.layers.HumanoidArmorLayer;
import net.minecraft.client.renderer.entity.state.HumanoidRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.item.ItemStack;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(HumanoidArmorLayer.class)
public abstract class ArmorLayerMixin {
    @Shadow private HumanoidModel<HumanoidRenderState> getArmorModel(HumanoidRenderState state, EquipmentSlot slot) {
        throw new AssertionError();
    }

    @Inject(method = "renderArmorPiece", at = @At("HEAD"), cancellable = true)
    private void moddedmc$armor(PoseStack pose, SubmitNodeCollector collector, ItemStack stack,
                                EquipmentSlot slot, int light, HumanoidRenderState state, CallbackInfo ci) {
        if (!HumanoidArmorLayer.shouldRender(stack, slot)) return;
        var def = ArmorCatalog.get(stack, slot);
        if (def == null) return;
        var model = getArmorModel(state, slot);
        if (def.geometry() == null) {
            var texture = def.texture(slot);
            var type = stack.hasFoil() ? RenderTypes.armorCutoutNoCullGlint(texture) : RenderTypes.armorCutoutNoCull(texture);
            collector.submitModel(model, state, pose, type, light, OverlayTexture.NO_OVERLAY, state.outlineColor);
            ci.cancel();
        } else if (FabricLoader.getInstance().isModLoaded("geckolib")
                && ArmorRigs.render(def, ArmorCatalog.wearer(state), state, model, slot, stack, pose, collector, light)) {
            ci.cancel();
        }
    }
}
