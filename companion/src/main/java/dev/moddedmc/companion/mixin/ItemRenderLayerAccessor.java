package dev.moddedmc.companion.mixin;

import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.resources.model.cuboid.ItemTransform;
import org.joml.Matrix4f;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;

@Mixin(ItemStackRenderState.LayerRenderState.class)
interface ItemRenderLayerAccessor {
    @Accessor("itemTransform")
    ItemTransform moddedmc$itemTransform();
    @Accessor("localTransform")
    Matrix4f moddedmc$localTransform();
}
