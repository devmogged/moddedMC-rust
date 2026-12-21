package dev.moddedmc.companion.mixin;

import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.renderer.state.gui.GuiRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Mutable;
import org.spongepowered.asm.mixin.gen.Accessor;

/** Lets a screen submit its own picture-in-picture state, as the built-in entity preview does. */
@Mixin(GuiGraphicsExtractor.class)
public interface GuiGraphicsExtractorAccessor {
    @Accessor("guiRenderState")
    GuiRenderState moddedmc$guiRenderState();

    // Slot widgets read the cursor from the graphics object, so a scaled panel moves it.
    @Accessor("mouseX") int moddedmc$mouseX();
    @Accessor("mouseY") int moddedmc$mouseY();
    @Mutable @Accessor("mouseX") void moddedmc$setMouseX(int x);
    @Mutable @Accessor("mouseY") void moddedmc$setMouseY(int y);
}
