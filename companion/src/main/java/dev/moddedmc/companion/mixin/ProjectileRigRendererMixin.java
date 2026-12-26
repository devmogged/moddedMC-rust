package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import dev.moddedmc.companion.MobModels;
import dev.moddedmc.companion.MobPresentation;
import dev.moddedmc.companion.rig.DisplayRigs;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.culling.Frustum;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.client.renderer.entity.EntityRenderer;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.Display;
import net.minecraft.world.entity.Interaction;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.projectile.arrow.AbstractArrow;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(EntityRenderer.class)
abstract class ProjectileRigRendererMixin {
    @Inject(method = "shouldRender", at = @At("HEAD"), cancellable = true)
    private void moddedmc$hideRigCarrier(Entity entity, Frustum frustum, double x, double y,
                                                double z, float delta, CallbackInfoReturnable<Boolean> cir) {
        if (entity instanceof Display.BlockDisplay && MobPresentation.replacesFallback(entity)) {
            cir.setReturnValue(false);
            return;
        }
        if ((entity instanceof AbstractArrow
                || entity instanceof LivingEntity living && (living.isDeadOrDying() || living.deathTime > 0))
                && FabricLoader.getInstance().isModLoaded("geckolib")
                && DisplayRigs.hasCarrierRig(entity)) {
            cir.setReturnValue(false);
        }
    }

    @Inject(method = "extractRenderState", at = @At("TAIL"))
    private void moddedmc$extractProjectile(Entity entity, EntityRenderState state, float delta, CallbackInfo ci) {
        var holder = (MobModels.ProjectileHolder) state;
        holder.moddedmc$projectileFrame(null);
        if (!(entity instanceof Interaction) || state.isInvisible && !state.appearsGlowing()) return;
        var presentation = MobPresentation.state(entity);
        var frame = MobModels.projectileFrame(presentation, delta);
        if (frame == null) return;
        var direction = entity.position().subtract(entity.oldPosition());
        double distance = direction.lengthSqr();
        float yaw = entity.getYRot(delta);
        float pitch = entity.getXRot(delta);
        if (distance >= 1.0e-8 && distance <= 100) {
            yaw = (float) Math.toDegrees(Math.atan2(-direction.x, direction.z));
            pitch = (float) Math.toDegrees(Math.atan2(-direction.y, Math.hypot(direction.x, direction.z)));
        }
        holder.moddedmc$projectileFrame(new MobModels.ProjectileFrame(frame, yaw, pitch, presentation.actorStyle()));
    }

    @Inject(method = "submit", at = @At("TAIL"))
    private void moddedmc$submitProjectile(EntityRenderState state, PoseStack pose, SubmitNodeCollector collector,
                                           CameraRenderState camera, CallbackInfo ci) {
        var projectile = ((MobModels.ProjectileHolder) state).moddedmc$projectileFrame();
        if (projectile == null) return;
        var frame = projectile.model();
        pose.pushPose();
        pose.rotate(Axis.YP.rotationDegrees(-projectile.yaw()));
        pose.rotate(Axis.XP.rotationDegrees(projectile.pitch()));
        float scale = frame.definition().scale();
        pose.scale(scale, -scale, -scale);
        var type = switch (projectile.pass(state.isInvisible)) {
            case OUTLINE -> RenderTypes.outline(frame.texture());
            case TRANSLUCENT -> RenderTypes.entityTranslucent(frame.texture());
            case CUTOUT -> RenderTypes.entityCutout(frame.texture());
        };
        collector.submitModel(frame.definition().model(), frame, pose, type, state.lightCoords,
                OverlayTexture.NO_OVERLAY, projectile.color(state.isInvisible), null, state.outlineColor);
        pose.popPose();
    }
}
