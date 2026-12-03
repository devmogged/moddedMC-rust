package dev.moddedmc.testkit.reference.mixin;

import com.simibubi.create.content.kinetics.base.KineticBlockEntity;
import com.simibubi.create.content.kinetics.base.RotatingInstance;
import com.simibubi.create.content.kinetics.base.SingleAxisRotatingVisual;
import dev.engine_room.flywheel.api.model.Model;
import dev.engine_room.flywheel.api.visualization.VisualizationContext;
import dev.moddedmc.testkit.reference.CreateVisualAccess;
import net.minecraft.core.Direction;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(value = SingleAxisRotatingVisual.class, remap = false)
abstract class SingleAxisRotatingVisualMixin implements CreateVisualAccess {
    @Shadow @Final protected RotatingInstance rotatingModel;
    @Unique private Model testkit$actualModel;

    @Inject(method = "<init>(Ldev/engine_room/flywheel/api/visualization/VisualizationContext;Lcom/simibubi/create/content/kinetics/base/KineticBlockEntity;FLnet/minecraft/core/Direction;Ldev/engine_room/flywheel/api/model/Model;)V", at = @At("RETURN"))
    private void testkit$captureModel(VisualizationContext context, KineticBlockEntity entity, float partialTick,
                                      Direction facing, Model model, CallbackInfo info) {
        testkit$actualModel = model;
    }

    @Override public Model testkit$model() { return testkit$actualModel; }
    @Override public RotatingInstance testkit$instance() { return rotatingModel; }
}
