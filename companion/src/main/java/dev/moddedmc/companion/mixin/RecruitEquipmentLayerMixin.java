package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.RecruitEquipmentLayer;
import net.minecraft.client.model.npc.VillagerModel;
import net.minecraft.client.renderer.entity.AgeableMobRenderer;
import net.minecraft.client.renderer.entity.EntityRendererProvider;
import net.minecraft.client.renderer.entity.VillagerRenderer;
import net.minecraft.client.renderer.entity.state.VillagerRenderState;
import net.minecraft.client.renderer.item.ItemModelResolver;
import net.minecraft.world.entity.npc.villager.Villager;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(VillagerRenderer.class)
abstract class RecruitEquipmentLayerMixin extends AgeableMobRenderer<Villager, VillagerRenderState, VillagerModel> {
    @Unique private ItemModelResolver moddedmc$equipmentResolver;

    protected RecruitEquipmentLayerMixin(EntityRendererProvider.Context context, VillagerModel adult, VillagerModel baby, float shadow) {
        super(context, adult, baby, shadow);
    }

    @Inject(method = "<init>", at = @At("TAIL"))
    private void moddedmc$registerRecruitArmor(EntityRendererProvider.Context context, CallbackInfo ci) {
        moddedmc$equipmentResolver = context.getItemModelResolver();
        addLayer(new RecruitEquipmentLayer(this, context));
    }

    @Inject(method = "createRenderState()Lnet/minecraft/client/renderer/entity/state/VillagerRenderState;",
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$createEquipmentState(CallbackInfoReturnable<VillagerRenderState> ci) {
        ci.setReturnValue(new RecruitEquipmentLayer.State());
    }

    @Inject(method = "extractRenderState(Lnet/minecraft/world/entity/npc/villager/Villager;Lnet/minecraft/client/renderer/entity/state/VillagerRenderState;F)V",
            at = @At("TAIL"))
    private void moddedmc$extractRecruitArmor(Villager villager, VillagerRenderState state, float delta, CallbackInfo ci) {
        RecruitEquipmentLayer.capture(villager, state, delta, moddedmc$equipmentResolver);
    }
}
