package dev.moddedmc.testkit.reference.mixin;

import it.unimi.dsi.fastutil.objects.ObjectArrayList;
import net.minecraft.client.renderer.LevelRenderer;
import net.minecraft.client.renderer.chunk.SectionRenderDispatcher;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;

/** Read the exact visible render sections; the queue alone can be empty during uploads. */
@Mixin(LevelRenderer.class)
public interface LevelRendererAccess {
    @Accessor("visibleSections")
    ObjectArrayList<SectionRenderDispatcher.RenderSection> testkit$visibleSections();
}
