package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.MobModels;
import dev.moddedmc.companion.MobPresentation;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;

@Mixin(LivingEntityRenderState.class)
abstract class MobModelStateMixin implements MobModels.Holder, MobPresentation.HorizontalHolder {
    @Unique private MobPresentation.Horizontal moddedmc$horizontal;

    @Override public MobPresentation.Horizontal moddedmc$horizontal() {
        return moddedmc$horizontal;
    }

    @Override public void moddedmc$horizontal(MobPresentation.Horizontal pose) {
        moddedmc$horizontal = pose;
    }
    @Unique private MobModels.Frame moddedmc$frame;

    @Override public MobModels.Frame moddedmc$mobFrame() {
        return moddedmc$frame;
    }

    @Override public void moddedmc$mobFrame(MobModels.Frame frame) {
        moddedmc$frame = frame;
    }
}
