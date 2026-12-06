package dev.moddedmc.companion;

import com.mojang.blaze3d.vertex.PoseStack;
import net.minecraft.client.model.HumanoidModel;
import net.minecraft.client.model.geom.ModelLayers;
import net.minecraft.client.model.npc.VillagerModel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.ArmorModelSet;
import net.minecraft.client.renderer.entity.EntityRendererProvider;
import net.minecraft.client.renderer.entity.HumanoidMobRenderer;
import net.minecraft.client.renderer.entity.RenderLayerParent;
import net.minecraft.client.renderer.entity.layers.HumanoidArmorLayer;
import net.minecraft.client.renderer.entity.layers.RenderLayer;
import net.minecraft.client.renderer.entity.state.HumanoidRenderState;
import net.minecraft.client.renderer.entity.state.VillagerRenderState;
import net.minecraft.client.renderer.item.ItemModelResolver;
import net.minecraft.world.entity.npc.villager.Villager;

/** Use native equipment assets on registered recruits carried by the villager renderer. */
public final class RecruitEquipmentLayer extends RenderLayer<VillagerRenderState, VillagerModel> {
    private final HumanoidArmorLayer<HumanoidRenderState, HumanoidModel<HumanoidRenderState>, HumanoidModel<HumanoidRenderState>> armor;

    public RecruitEquipmentLayer(RenderLayerParent<VillagerRenderState, VillagerModel> parent,
                                 EntityRendererProvider.Context context) {
        super(parent);
        var adult = ArmorModelSet.bake(ModelLayers.ZOMBIE_VILLAGER_ARMOR, context.getModelSet(),
                HumanoidModel<HumanoidRenderState>::new);
        var baby = ArmorModelSet.bake(ModelLayers.ZOMBIE_VILLAGER_BABY_ARMOR, context.getModelSet(),
                HumanoidModel<HumanoidRenderState>::new);
        armor = new HumanoidArmorLayer<>(adult::head, adult, baby, context.getEquipmentRenderer());
    }

    public static final class State extends VillagerRenderState {
        private boolean equippedRecruit;
        private HumanoidRenderState armor;
    }

    public static void capture(Villager villager, VillagerRenderState state, float delta, ItemModelResolver resolver) {
        if (!(state instanceof State equipment)) return;
        var presentation = MobPresentation.state(villager);
        equipment.equippedRecruit = presentation != null && presentation.pose().equals("recruit_equipment")
                && presentation.kind().getNamespace().equals("recruits");
        if (!equipment.equippedRecruit) return;
        if (equipment.armor == null) equipment.armor = new HumanoidRenderState();
        var armor = equipment.armor;
        armor.entityType = state.entityType;
        armor.pose = state.pose;
        armor.bodyRot = state.bodyRot;
        armor.yRot = state.yRot;
        armor.xRot = state.xRot;
        armor.ageInTicks = state.ageInTicks;
        armor.walkAnimationPos = state.walkAnimationPos;
        armor.walkAnimationSpeed = state.walkAnimationSpeed;
        armor.scale = state.scale;
        armor.ageScale = state.ageScale;
        armor.isBaby = state.isBaby;
        armor.outlineColor = state.outlineColor;
        armor.rightArmPose = HumanoidModel.ArmPose.EMPTY;
        armor.leftArmPose = HumanoidModel.ArmPose.EMPTY;
        HumanoidMobRenderer.extractHumanoidRenderState(villager, armor, delta, resolver);
        ArmorCatalog.remember(villager, armor);
    }

    @Override
    public void submit(PoseStack pose, SubmitNodeCollector collector, int light, VillagerRenderState state,
                       float yaw, float pitch) {
        if (state instanceof State equipment && equipment.equippedRecruit
                && (!state.isInvisible || state.appearsGlowing())) {
            armor.submit(pose, collector, light, equipment.armor, yaw, pitch);
        }
    }
}
