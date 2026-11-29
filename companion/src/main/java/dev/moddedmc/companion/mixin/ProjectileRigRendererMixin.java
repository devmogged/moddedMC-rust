package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.rig.DisplayRigs;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.renderer.culling.Frustum;
import net.minecraft.client.renderer.entity.EntityRenderer;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.projectile.arrow.AbstractArrow;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(EntityRenderer.class)
abstract class ProjectileRigRendererMixin {
    @Inject(method = "shouldRender", at = @At("HEAD"), cancellable = true)
    private void moddedmc$hideRigCarrier(Entity entity, Frustum frustum, double x, double y,
                                                double z, float delta, CallbackInfoReturnable<Boolean> cir) {
        if ((entity instanceof AbstractArrow
                || entity instanceof LivingEntity living && (living.isDeadOrDying() || living.deathTime > 0))
                && FabricLoader.getInstance().isModLoaded("geckolib")
                && DisplayRigs.hasCarrierRig(entity)) {
            cir.setReturnValue(false);
        }
    }
}
