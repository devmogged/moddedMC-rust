package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.MobModels;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;

@Mixin(LivingEntityRenderState.class)
abstract class MobModelStateMixin implements MobModels.Holder {
    @Unique private MobModels.Frame moddedmc$frame;

    @Override public MobModels.Frame moddedmc$mobFrame() {
        return moddedmc$frame;
    }

    @Override public void moddedmc$mobFrame(MobModels.Frame frame) {
        moddedmc$frame = frame;
    }
}
