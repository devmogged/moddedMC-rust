package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import com.llamalad7.mixinextras.sugar.Local;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import dev.moddedmc.companion.LootrArt;
import dev.moddedmc.companion.NativeContainerPresentation;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.model.geom.PartPose;
import net.minecraft.client.model.geom.builders.CubeDeformation;
import net.minecraft.client.model.geom.builders.CubeListBuilder;
import net.minecraft.client.model.geom.builders.LayerDefinition;
import net.minecraft.client.model.geom.builders.MeshDefinition;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.blockentity.DecoratedPotRenderer;
import net.minecraft.client.renderer.blockentity.state.DecoratedPotRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.client.resources.model.sprite.SpriteId;
import net.minecraft.world.level.block.entity.PotDecorations;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(DecoratedPotRenderer.class)
abstract class LootrPotRendererMixin {
    @Unique private ModelPart moddedmc$brokenPot;
    @Unique private SpriteId moddedmc$baseSkin;

    // The MIT-licensed release renderer uses a separate broken pot model,
    // rather than flattening a complete decorated pot.
    @Unique private ModelPart moddedmc$brokenModel() {
        if (moddedmc$brokenPot != null) return moddedmc$brokenPot;
        var mesh = new MeshDefinition();
        var root = mesh.getRoot();
        var shards = root.addOrReplaceChild("shards", CubeListBuilder.create(), PartPose.ZERO);
        shards.addOrReplaceChild("angled", CubeListBuilder.create().texOffs(17, 21)
                .addBox(-0.5f, -0.5f, -4.5f, 5, 1, 6, CubeDeformation.NONE),
                PartPose.offsetAndRotation(3.5f, -3.5f, 1.5f, 0, 0, 0.829f));
        shards.addOrReplaceChild("middle", CubeListBuilder.create().texOffs(14, 19)
                .addBox(-4.5f, -0.5f, -4.5f, 9, 1, 8, CubeDeformation.NONE),
                PartPose.offsetAndRotation(-1, -1.5f, 0.5f, 0, 0.1309f, 0));
        shards.addOrReplaceChild("base", CubeListBuilder.create().texOffs(4, 16)
                .addBox(-4.5f, -0.5f, -3.5f, 10, 1, 11, CubeDeformation.NONE),
                PartPose.offsetAndRotation(-1.5f, -0.5f, -1.5f, 0, -0.3054f, 0));
        root.addOrReplaceChild("open", CubeListBuilder.create().texOffs(0, 0)
                .addBox(-4, -0.5f, -4, 8, 3, 8, CubeDeformation.NONE)
                .texOffs(0, 5).addBox(-2.8257f, 2.4924f, -3, 6, 1, 6, CubeDeformation.NONE),
                PartPose.offsetAndRotation(-1.75f, -5, 0, 0, -0.1309f, -0.0873f));
        moddedmc$brokenPot = LayerDefinition.create(mesh, 64, 32).bakeRoot();
        return moddedmc$brokenPot;
    }

    @Inject(method = "submit(Lnet/minecraft/client/renderer/blockentity/state/DecoratedPotRenderState;"
            + "Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;"
            + "Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V",
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$brokenSkin(DecoratedPotRenderState state, PoseStack poses,
            SubmitNodeCollector nodes, CameraRenderState camera, CallbackInfo callback) {
        if (!NativeContainerPresentation.claimedPot(state)) return;
        var skin = LootrArt.pot(true);
        if (skin == null) return;
        var model = moddedmc$brokenModel();
        var texture = Minecraft.getInstance().getAtlasManager().get(skin);
        var layer = skin.renderType(RenderTypes::entitySolid);
        poses.pushPose();
        poses.translate(0.5, 0, 0.5);
        poses.rotate(Axis.YP.rotationDegrees(180 - state.direction.toYRot()));
        poses.scale(1, -1, -1);
        nodes.submitModelPart(model.getChild("open"), poses, layer, state.lightCoords,
                OverlayTexture.NO_OVERLAY, texture, -1, 0);
        nodes.submitModelPart(model.getChild("shards"), poses, layer, state.lightCoords,
                OverlayTexture.NO_OVERLAY, texture, -1, 0);
        poses.popPose();
        callback.cancel();
    }

    @WrapOperation(method = "submit(Lnet/minecraft/client/renderer/blockentity/state/DecoratedPotRenderState;"
            + "Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;"
            + "Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V",
            at = @At(value = "INVOKE", target = "Lnet/minecraft/client/renderer/blockentity/DecoratedPotRenderer;submit("
                    + "Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;"
                    + "IILnet/minecraft/world/level/block/entity/PotDecorations;I)V"))
    private void moddedmc$withBaseSkin(DecoratedPotRenderer renderer, PoseStack poses,
            SubmitNodeCollector nodes, int light, int overlay, PotDecorations decorations, int outline,
            Operation<Void> original, @Local(argsOnly = true) DecoratedPotRenderState state) {
        moddedmc$baseSkin = NativeContainerPresentation.lootrPot(state) ? LootrArt.pot(false) : null;
        try {
            original.call(renderer, poses, nodes, light, overlay, decorations, outline);
        } finally {
            moddedmc$baseSkin = null;
        }
    }

    @ModifyExpressionValue(method = "submit(Lcom/mojang/blaze3d/vertex/PoseStack;"
            + "Lnet/minecraft/client/renderer/SubmitNodeCollector;IILnet/minecraft/world/level/block/entity/PotDecorations;I)V",
            at = @At(value = "FIELD", target = "Lnet/minecraft/client/renderer/Sheets;DECORATED_POT_BASE:Lnet/minecraft/client/resources/model/sprite/SpriteId;"))
    private SpriteId moddedmc$baseSkin(SpriteId original) {
        return moddedmc$baseSkin == null ? original : moddedmc$baseSkin;
    }

    @Inject(method = "submit(Lnet/minecraft/client/renderer/blockentity/state/DecoratedPotRenderState;"
            + "Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;"
            + "Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V",
            at = @At(value = "INVOKE", target = "Lcom/mojang/blaze3d/vertex/PoseStack;pushPose()V",
                    ordinal = 0, shift = At.Shift.AFTER))
    private void moddedmc$claimedPot(DecoratedPotRenderState state, PoseStack poses, SubmitNodeCollector nodes,
            CameraRenderState camera, CallbackInfo callback) {
        if (NativeContainerPresentation.claimedPot(state)) poses.scale(1, 0.5f, 1);
    }
}
