package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.MachineRecipeGuide;
import dev.moddedmc.companion.PlayerActions;
import dev.moddedmc.companion.RecipeChoiceButton;
import java.util.List;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.Renderable;
import net.minecraft.client.gui.components.events.GuiEventListener;
import net.minecraft.client.gui.narration.NarratableEntry;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Screen.class)
abstract class InventoryWidgetMixin {
    @Shadow protected abstract <T extends GuiEventListener & Renderable & NarratableEntry> T addRenderableWidget(T widget);

    @Shadow protected abstract void removeWidget(GuiEventListener widget);

    @Unique private List<PlayerActions.InventoryWidget> moddedmc$inventoryWidgets;
    @Unique private RecipeChoiceButton moddedmc$recipeChoice;
    @Unique private Button moddedmc$machineGuide;

    @Inject(method = {"init(II)V", "rebuildWidgets"}, at = @At("TAIL"))
    private void moddedmc$addInventoryWidgets(CallbackInfo ci) {
        if (moddedmc$inventoryWidgets == null) {
            var screen = (Screen) (Object) this;
            moddedmc$inventoryWidgets = PlayerActions.inventoryWidgets(screen);
            moddedmc$inventoryWidgets.forEach(this::addRenderableWidget);
            moddedmc$recipeChoice = RecipeChoiceButton.create(screen, this::addRenderableWidget, this::removeWidget);
            if (moddedmc$recipeChoice != null) {
                addRenderableWidget(moddedmc$recipeChoice.button());
            }
            moddedmc$machineGuide = MachineRecipeGuide.button(screen);
            if (moddedmc$machineGuide != null) addRenderableWidget(moddedmc$machineGuide);
            var merchantButton = PlayerActions.merchantCycleButton(screen);
            if (merchantButton != null) addRenderableWidget(merchantButton);
        }
    }

    @Inject(method = "keyPressed", at = @At("HEAD"), cancellable = true)
    private void moddedmc$closeRecipeChoices(KeyEvent event, CallbackInfoReturnable<Boolean> cir) {
        if (event.isEscape() && moddedmc$recipeChoice != null
                && moddedmc$recipeChoice.dismiss()) {
            cir.setReturnValue(true);
        }
    }

    @Inject(method = "clearWidgets", at = @At("TAIL"))
    private void moddedmc$clearInventoryWidgets(CallbackInfo ci) {
        moddedmc$inventoryWidgets = null;
        moddedmc$recipeChoice = null;
        moddedmc$machineGuide = null;
    }

    @Inject(method = "extractRenderState", at = @At("HEAD"))
    private void moddedmc$positionInventoryWidgets(GuiGraphicsExtractor graphics, int mouseX, int mouseY,
                                                   float delta, CallbackInfo ci) {
        if (moddedmc$inventoryWidgets != null) {
            moddedmc$inventoryWidgets.forEach(PlayerActions.InventoryWidget::updatePosition);
        }
        if (moddedmc$recipeChoice != null) {
            moddedmc$recipeChoice.updatePosition();
        }
        if (moddedmc$machineGuide != null) {
            MachineRecipeGuide.refreshButton(moddedmc$machineGuide, (Screen) (Object) this);
        }
    }
}
