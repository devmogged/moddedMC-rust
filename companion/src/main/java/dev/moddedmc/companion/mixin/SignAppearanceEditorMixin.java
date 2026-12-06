package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.BlockEntityPresentation;
import net.minecraft.client.gui.screens.inventory.AbstractSignEditScreen;
import net.minecraft.client.gui.screens.inventory.HangingSignEditScreen;
import net.minecraft.client.gui.screens.inventory.SignEditScreen;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.entity.SignBlockEntity;
import net.minecraft.world.level.block.entity.SignTextSlot;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyArg;

@Mixin({SignEditScreen.class, HangingSignEditScreen.class})
abstract class SignAppearanceEditorMixin extends AbstractSignEditScreen {
    private SignAppearanceEditorMixin(SignBlockEntity sign, SignTextSlot slot, boolean filtered) {
        super(sign, slot, filtered);
    }

    @ModifyArg(method = "extractSignBackground", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/gui/GuiGraphicsExtractor;blit(Lcom/mojang/renderpearl/api/pipeline/RenderPipeline;Lnet/minecraft/resources/Identifier;IIFFIIII)V"), index = 1)
    private Identifier moddedmc$signEditorTexture(Identifier vanilla) {
        var style = BlockEntityPresentation.sign(sign.getBlockPos());
        return style == null ? vanilla : style.editor();
    }
}
