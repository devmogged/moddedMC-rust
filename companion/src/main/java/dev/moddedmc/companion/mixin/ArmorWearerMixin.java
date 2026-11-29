package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ArmorCatalog;
import net.minecraft.client.renderer.entity.EntityRenderer;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.world.entity.Entity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(EntityRenderer.class)
public abstract class ArmorWearerMixin {
    @Inject(method = "extractRenderState", at = @At("TAIL"))
    private void moddedmc$armorWearer(Entity entity, EntityRenderState state, float delta, CallbackInfo ci) {
        ArmorCatalog.remember(entity, state);
    }
}
