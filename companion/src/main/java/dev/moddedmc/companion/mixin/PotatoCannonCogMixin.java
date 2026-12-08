package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.Companion;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.item.ItemModelResolver;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.item.MissingItemModel;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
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
abstract class PotatoCannonCogMixin {
    private static final Identifier CANNON = Identifier.fromNamespaceAndPath("create", "potato_cannon");
    private static final Identifier COG = Identifier.fromNamespaceAndPath("create", "moddedmc/parts/potato_cannon/cog");
    private static final float COG_PIVOT_Y = 1f / 32f;
    private static final float COG_DEGREES_PER_TICK = -2.5f;
    private static final long COG_PERIOD = 144L;

    @Inject(method = "appendItemLayers", at = @At("TAIL"))
    private void moddedmc$appendCog(ItemStackRenderState state, ItemStack stack,
            ItemDisplayContext display, Level level, ItemOwner owner, int seed, CallbackInfo ci) {
        if (!Companion.negotiated() || state.isEmpty() || !CANNON.equals(stack.get(DataComponents.ITEM_MODEL))) return;
        var client = Minecraft.getInstance();
        var cog = client.getModelManager().getItemModel(COG);
        if (cog instanceof MissingItemModel) return;

        var layers = (ItemRenderStateAccessor) (Object) state;
        int index = layers.moddedmc$layerCount();
        var body = (ItemRenderLayerAccessor) (Object) layers.moddedmc$layers()[index - 1];
        ClientLevel clientLevel = level instanceof ClientLevel value ? value : client.level;
        cog.update(state, stack, (ItemModelResolver) (Object) this, display, clientLevel, owner, seed);
        if (layers.moddedmc$layerCount() == index) return;

        var layer = layers.moddedmc$layers()[index];
        // Create's partial cog model uses the body transform.
        layer.setItemTransform(body.moddedmc$itemTransform());
        float time = clientLevel == null ? 0 : Math.floorMod(clientLevel.getGameTime(), COG_PERIOD)
                + client.getDeltaTracker().getGameTimeDeltaPartialTick(false);
        layer.setLocalTransform(new Matrix4f().translate(0, COG_PIVOT_Y, 0)
                .rotateZ((float) Math.toRadians(time * COG_DEGREES_PER_TICK))
                .translate(0, -COG_PIVOT_Y, 0));
        state.setAnimated();
    }
}
