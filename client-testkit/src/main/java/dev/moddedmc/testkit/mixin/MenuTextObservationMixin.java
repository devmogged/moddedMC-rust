package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Pseudo;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.ModifyArg;
import org.spongepowered.asm.mixin.injection.ModifyArgs;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.invoke.arg.Args;

/** Observe the actual draw calls after the layout applies visibility and font clipping. */
@Pseudo
@Mixin(targets = "dev.moddedmc.companion.PackScreen", remap = false)
abstract class MenuTextObservationMixin implements Observations.MenuText {
    @Unique private final List<Observations.MenuLabel> testkit$labels = new ArrayList<>();
    @Unique private String testkit$hint = "";

    @Override public List<Observations.MenuLabel> testkitLabels() { return testkit$labels; }
    @Override public String testkitSlotHint() { return testkit$hint; }

    @Inject(method = "extractLabels", at = @At("HEAD"))
    private void testkitClearLabels(CallbackInfo ci) {
        testkit$labels.clear();
    }

    @ModifyArgs(method = "extractLabels", at = @At(value = "INVOKE", target =
        "Lnet/minecraft/client/gui/GuiGraphicsExtractor;text(Lnet/minecraft/client/gui/Font;Lnet/minecraft/network/chat/Component;IIIZ)V"))
    private void testkitLabel(Args args) {
        if (!Observations.ENABLED) return;
        String value = args.<Component>get(1).getString();
        if (!value.isEmpty()) testkit$labels.add(new Observations.MenuLabel(value, args.get(2), args.get(3), args.get(4)));
    }

    @Inject(method = "extractContents", at = @At("HEAD"))
    private void testkitClearHint(CallbackInfo ci) {
        testkit$hint = "";
    }

    @ModifyArg(method = "extractContents", index = 1, at = @At(value = "INVOKE", target =
        "Lnet/minecraft/client/gui/GuiGraphicsExtractor;setTooltipForNextFrame(Lnet/minecraft/client/gui/Font;Lnet/minecraft/network/chat/Component;II)V"))
    private Component testkitHint(Component hint) {
        if (Observations.ENABLED) testkit$hint = hint.getString();
        return hint;
    }
}
