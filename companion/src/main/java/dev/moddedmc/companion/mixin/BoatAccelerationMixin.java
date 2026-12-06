package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import dev.moddedmc.companion.BoatAcceleration;
import net.minecraft.world.entity.vehicle.boat.AbstractBoat;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(AbstractBoat.class)
abstract class BoatAccelerationMixin {
    @ModifyExpressionValue(method = "controlBoat", at = @At(value = "CONSTANT", args = "floatValue=0.04F"))
    private float moddedmc$forwardAcceleration(float original) {
        return BoatAcceleration.scale((AbstractBoat) (Object) this, original);
    }

    @ModifyExpressionValue(method = "controlBoat", at = @At(value = "CONSTANT", args = "floatValue=0.005F"), require = 2)
    private float moddedmc$reverseAndPaddleAcceleration(float original) {
        return BoatAcceleration.scale((AbstractBoat) (Object) this, original);
    }
}
