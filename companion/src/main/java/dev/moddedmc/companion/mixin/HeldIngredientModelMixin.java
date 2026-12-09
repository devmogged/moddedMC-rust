package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.HeldIngredientPresentation;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.item.ItemModelResolver;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.item.MissingItemModel;
import net.minecraft.core.component.DataComponents;
import net.minecraft.world.entity.ItemOwner;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.Level;
import org.joml.Matrix4f;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ItemModelResolver.class)
abstract class HeldIngredientModelMixin {
    @Inject(method = "appendItemLayers", at = @At("HEAD"), cancellable = true)
    private void moddedmc$ingredient(ItemStackRenderState state, ItemStack stack,
            ItemDisplayContext display, Level level, ItemOwner owner, int seed, CallbackInfo ci) {
        if (display == ItemDisplayContext.GUI || !state.isEmpty()) return;
        var spec = HeldIngredientPresentation.read(stack);
        if (spec == null) return;
        var client = Minecraft.getInstance();
        ClientLevel clientLevel = level instanceof ClientLevel value ? value : client.level;
        var bodyModel = client.getModelManager().getItemModel(spec.bodyModel());
        if (bodyModel instanceof MissingItemModel) return;
        var ingredient = spec.ingredientStack(clientLevel);
        var modelId = ingredient.get(DataComponents.ITEM_MODEL);
        if (ingredient.isEmpty() || modelId == null) return;
        var model = client.getModelManager().getItemModel(modelId);
        if (model instanceof MissingItemModel) return;

        var resolver = (ItemModelResolver) (Object) this;
        bodyModel.update(state, stack, resolver, display, clientLevel, owner, seed);
        ci.cancel();
        var layers = (ItemRenderStateAccessor) (Object) state;
        int index = layers.moddedmc$layerCount();
        // A declared base model is one ordinary item layer, not a composite renderer.
        if (index != 1) return;
        var body = layers.moddedmc$layers()[0];
        var bodyAccess = (ItemRenderLayerAccessor) (Object) body;
        var bodyTransform = bodyAccess.moddedmc$itemTransform();
        model.update(state, ingredient, resolver,
                ItemDisplayContext.FIXED, clientLevel, owner, seed);
        if (layers.moddedmc$layerCount() == index) return;

        float phase = spec.phase(clientLevel, client.getDeltaTracker().getGameTimeDeltaPartialTick(false));
        float hop = (float) Math.sin(Math.PI * phase);
        float rotation = spec.ingredientRotation() + spec.flipDegrees() * (phase + (spec.flipped() ? 1 : 0));
        // ItemTransform already translates the cuboid by -0.5. Local transforms
        // therefore operate in uncentered block-model coordinates.
        var attachment = new Matrix4f().translate(0.5f, spec.ingredientY() + spec.hopHeight() * hop, 0.5f)
                .rotateX((float) Math.toRadians(rotation)).scale(spec.ingredientScale());
        for (int i = index; i < layers.moddedmc$layerCount(); i++) {
            var layer = layers.moddedmc$layers()[i];
            var access = (ItemRenderLayerAccessor) (Object) layer;
            var fixed = new PoseStack();
            access.moddedmc$itemTransform().apply(false, fixed.last());
            var transform = new Matrix4f(attachment).mul(fixed.last().pose()).mul(access.moddedmc$localTransform());
            layer.setItemTransform(bodyTransform);
            layer.setLocalTransform(transform);
        }
        if (display.firstPerson() && spec.flipping()) {
            float pitch = spec.bodyPitch() * (float) Math.sin(2 * Math.PI * phase);
            body.setLocalTransform(new Matrix4f().translate(0, 0, spec.bodyPivotZ())
                    .rotateX((float) Math.toRadians(pitch)).translate(0, 0, -spec.bodyPivotZ())
                    .translate(0, 0, spec.bodyDepth() * hop).mul(bodyAccess.moddedmc$localTransform()));
        }
        state.setAnimated();
    }
}
