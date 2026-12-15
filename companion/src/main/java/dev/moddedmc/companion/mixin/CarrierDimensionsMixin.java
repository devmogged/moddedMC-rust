package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.ModifyReturnValue;
import dev.moddedmc.companion.CarrierDimensions;
import dev.moddedmc.companion.MobIdentity;
import net.minecraft.world.entity.EntityDimensions;
import net.minecraft.world.entity.LivingEntity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(LivingEntity.class)
abstract class CarrierDimensionsMixin implements CarrierDimensions.Holder, MobIdentity.Holder {
    @Unique private CarrierDimensions.Size moddedmc$carrierDimensions;
    @Unique private MobIdentity moddedmc$identity;

    @Override public MobIdentity moddedmc$mobIdentity() { return moddedmc$identity; }
    @Override public void moddedmc$setMobIdentity(MobIdentity identity) { moddedmc$identity = identity; }

    @Override
    public void moddedmc$setCarrierDimensions(CarrierDimensions.Size size) {
        if (size.equals(moddedmc$carrierDimensions)) return;
        moddedmc$carrierDimensions = size;
        ((LivingEntity) (Object) this).refreshDimensions();
    }

    @ModifyReturnValue(method = "getDimensions", at = @At("RETURN"))
    private EntityDimensions moddedmc$replaceDimensions(EntityDimensions original) {
        return moddedmc$carrierDimensions == null ? original : moddedmc$carrierDimensions.applyTo(original);
    }
}
