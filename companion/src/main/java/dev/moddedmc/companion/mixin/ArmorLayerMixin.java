package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import dev.moddedmc.companion.ArmorCatalog;
import dev.moddedmc.companion.ArmorRigs;
import dev.moddedmc.companion.EquipmentOverlays;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.HumanoidModel;
import net.minecraft.client.model.geom.builders.CubeDeformation;
import net.minecraft.client.model.geom.builders.LayerDefinition;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.layers.HumanoidArmorLayer;
import net.minecraft.client.renderer.entity.state.HumanoidRenderState;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.Pose;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.component.CustomData;
import net.minecraft.world.item.component.DyedItemColor;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.ModifyArgs;
import org.spongepowered.asm.mixin.injection.invoke.arg.Args;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(HumanoidArmorLayer.class)
public abstract class ArmorLayerMixin {
    @Shadow private HumanoidModel<HumanoidRenderState> getArmorModel(HumanoidRenderState state, EquipmentSlot slot) {
        throw new AssertionError();
    }

    @Unique private HumanoidModel<HumanoidRenderState> moddedmc$innerChest;

    @ModifyArgs(method = "renderArmorPiece", at = @At(value = "INVOKE", target =
            "Lnet/minecraft/client/renderer/entity/layers/EquipmentLayerRenderer;renderLayers("
            + "Lnet/minecraft/client/resources/model/EquipmentClientInfo$LayerType;Lnet/minecraft/resources/ResourceKey;"
            + "Lnet/minecraft/client/model/Model;Ljava/lang/Object;Lnet/minecraft/world/item/ItemStack;"
            + "Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;II)V"))
    private void moddedmc$wornGeometry(Args args) {
        args.set(2, EquipmentOverlays.armorModel(args.get(4), args.get(2)));
    }


    @Inject(method = "renderArmorPiece", at = @At("HEAD"), cancellable = true)
    private void moddedmc$armor(PoseStack pose, SubmitNodeCollector collector, ItemStack stack,
                                EquipmentSlot slot, int light, HumanoidRenderState state, CallbackInfo ci) {
        var def = ArmorCatalog.get(stack, slot);
        if (def == null || !HumanoidArmorLayer.shouldRender(stack, slot)) return;
        var model = getArmorModel(state, slot);
        if (!def.itemParts().isEmpty()) {
            if (def.innerTexture() != null) {
                if (moddedmc$innerChest == null) {
                    var inner = new CubeDeformation(0.5f);
                    var mesh = HumanoidModel.createArmorMeshSet(inner, inner).chest();
                    moddedmc$innerChest = new HumanoidModel<>(LayerDefinition.create(mesh, 64, 32).bakeRoot());
                }
                moddedmc$submitTexture(moddedmc$innerChest, def.innerTexture(), pose, collector, light, state, stack.hasFoil());
            }
            if (!def.textures().isEmpty()) {
                moddedmc$submitTexture(model, def.texture(slot), pose, collector, light, state, stack.hasFoil());
            }
            if (!state.hasPose(Pose.SLEEPING)) {
                model.setupAnim(state);
                var client = Minecraft.getInstance();
                var wearer = ArmorCatalog.wearer(state);
                double time = client.level == null ? state.ageInTicks
                    : client.level.getGameTime() + state.ageInTicks % 1;
                for (var part : def.itemParts()) {
                    pose.pushPose();
                    var anchor = switch (part.bone()) {
                        case BODY -> model.body;
                        case HEAD -> model.head;
                        case LEFT_ARM -> model.leftArm;
                        case RIGHT_ARM -> model.rightArm;
                        case LEFT_LEG -> model.leftLeg;
                        case RIGHT_LEG -> model.rightLeg;
                    };
                    anchor.translateAndRotate(pose);
                    var offset = part.offset();
                    pose.translate(offset.get(0), offset.get(1), offset.get(2));
                    pose.scale(1, -1, -1);
                    pose.rotateDegrees(Axis.YP, part.yaw());
                    var pivot = part.pivot();
                    if (part.spinX() != 0) {
                        pose.rotateAround(Axis.XP.rotationDegrees((float) ((time * part.spinX()) % 360)),
                            pivot.get(0), pivot.get(1), pivot.get(2));
                    }
                    var rendered = new ItemStack(Items.PAPER);
                    rendered.set(DataComponents.ITEM_MODEL, part.model());
                    if (!part.tintKeys().isEmpty()) {
                        var data = stack.getOrDefault(DataComponents.CUSTOM_DATA, CustomData.EMPTY).copyTag();
                        for (var key : part.tintKeys()) {
                            var color = data.getInt(key);
                            if (color.isPresent()) {
                                rendered.set(DataComponents.DYED_COLOR, new DyedItemColor(color.get() & 0xffffff));
                                break;
                            }
                        }
                    }
                    if (stack.hasFoil()) rendered.set(DataComponents.ENCHANTMENT_GLINT_OVERRIDE, true);
                    var rendering = new ItemStackRenderState();
                    client.getItemModelResolver().updateForTopItem(rendering, rendered,
                        ItemDisplayContext.NONE, client.level, wearer, 0);
                    rendering.submit(pose, collector, light, OverlayTexture.NO_OVERLAY, state.outlineColor);
                    pose.popPose();
                }
            }
            ci.cancel();
        } else if (def.geometry() == null) {
            moddedmc$submitTexture(model, def.texture(slot), pose, collector, light, state, stack.hasFoil());
            ci.cancel();
        } else if (FabricLoader.getInstance().isModLoaded("geckolib")
                && ArmorRigs.render(def, ArmorCatalog.wearer(state), state, model, slot, stack, pose, collector, light)) {
            ci.cancel();
        }
    }

    @Unique
    private static void moddedmc$submitTexture(HumanoidModel<HumanoidRenderState> model, Identifier texture,
                                               PoseStack pose, SubmitNodeCollector collector, int light,
                                               HumanoidRenderState state, boolean foil) {
        var type = foil ? RenderTypes.armorCutoutNoCullGlint(texture) : RenderTypes.armorCutoutNoCull(texture);
        collector.submitModel(model, state, pose, type, light, OverlayTexture.NO_OVERLAY, state.outlineColor);
    }
}
