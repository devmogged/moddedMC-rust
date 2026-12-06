package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.MobModels;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;

@Mixin(EntityRenderState.class)
abstract class ProjectileModelStateMixin implements MobModels.ProjectileHolder {
    @Unique private MobModels.ProjectileFrame moddedmc$projectile;

    @Override public MobModels.ProjectileFrame moddedmc$projectileFrame() {
        return moddedmc$projectile;
    }

    @Override public void moddedmc$projectileFrame(MobModels.ProjectileFrame frame) {
        moddedmc$projectile = frame;
    }
}
