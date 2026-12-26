package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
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
    @Unique private final List<Observations.GaugeFill> testkit$fills = new ArrayList<>();
    @Unique private final List<Observations.GaugeTile> testkit$tiles = new ArrayList<>();

    @Override public List<Observations.MenuLabel> testkitLabels() { return testkit$labels; }
    @Override public String testkitSlotHint() { return testkit$hint; }
    @Override public List<Observations.GaugeFill> testkitGaugeFills() { return List.copyOf(testkit$fills); }
    @Override public List<Observations.GaugeTile> testkitGaugeTiles() { return List.copyOf(testkit$tiles); }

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

    @Inject(method = "extractBackground", at = @At("HEAD"))
    private void testkitClearFills(CallbackInfo ci) {
        testkit$fills.clear();
        testkit$tiles.clear();
    }

    @ModifyArgs(method = "extractFluidGauge", require = 0, at = @At(value = "INVOKE", target =
        "Lnet/minecraft/client/gui/GuiGraphicsExtractor;fill(IIIII)V"))
    private void testkitGaugeFill(Args args) {
        if (!Observations.ENABLED || testkit$fills.size() >= 16) return;
        int color = args.get(4);
        if (color != 0xff326fbd && color != 0xffd66d24) return;
        int x = args.get(0), y = args.get(1), right = args.get(2), bottom = args.get(3);
        if (right > x && bottom > y) {
            testkit$fills.add(new Observations.GaugeFill(x, y, right - x, bottom - y, color));
        }
    }

    @ModifyArgs(method = "extractFluidGauge", require = 0, at = @At(value = "INVOKE", target =
        "Lnet/minecraft/client/gui/GuiGraphicsExtractor;blit(Lcom/mojang/renderpearl/api/pipeline/RenderPipeline;Lnet/minecraft/resources/Identifier;IIFFIIIII)V"))
    private void testkitGaugeTile(Args args) {
        if (!Observations.ENABLED || testkit$tiles.size() >= 16) return;
        Identifier atlas = args.get(1);
        int color = args.get(10);
        testkit$tiles.add(new Observations.GaugeTile(atlas.toString(), args.get(2), args.get(3),
                args.get(6), args.get(7), color, (color >>> 24) == 255));
    }

    @Inject(method = "extractTooltip", at = @At("HEAD"))
    private void testkitClearHint(CallbackInfo ci) {
        testkit$hint = "";
    }

    @ModifyArg(method = "extractTooltip", index = 1, at = @At(value = "INVOKE", target =
        "Lnet/minecraft/client/gui/GuiGraphicsExtractor;setTooltipForNextFrame(Lnet/minecraft/client/gui/Font;Lnet/minecraft/network/chat/Component;II)V"))
    private Component testkitHint(Component hint) {
        if (Observations.ENABLED) testkit$hint = hint.getString();
        return hint;
    }

    @ModifyArg(method = "extractTooltip", index = 1, require = 0, at = @At(value = "INVOKE", target =
        "Lnet/minecraft/client/gui/GuiGraphicsExtractor;setComponentTooltipForNextFrame(Lnet/minecraft/client/gui/Font;Ljava/util/List;II)V"))
    private List<Component> testkitComponentHint(List<Component> hint) {
        if (Observations.ENABLED) {
            testkit$hint = String.join("\n", hint.stream().map(Component::getString).toList());
        }
        return hint;
    }
}
