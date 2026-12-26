package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.MobModels;
import dev.moddedmc.companion.MobEquipmentAnchors;
import dev.moddedmc.companion.CustomEffectGlows;
import dev.moddedmc.companion.MobPresentation;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;

@Mixin(LivingEntityRenderState.class)
abstract class MobModelStateMixin implements MobModels.Holder, MobPresentation.HorizontalHolder,
        CustomEffectGlows.Holder, MobEquipmentAnchors.Holder {
    @Unique private MobEquipmentAnchors.Captured moddedmc$equipmentAnchors;

    @Override public MobEquipmentAnchors.Captured moddedmc$equipmentAnchors() {
        return moddedmc$equipmentAnchors;
    }

    @Override public void moddedmc$equipmentAnchors(MobEquipmentAnchors.Captured equipment) {
        moddedmc$equipmentAnchors = equipment;
    }

    @Unique private int moddedmc$effectGlow;
    @Override public int moddedmc$effectGlow() { return moddedmc$effectGlow; }
    @Override public void moddedmc$effectGlow(int color) { moddedmc$effectGlow = color; }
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
