package dev.moddedmc.companion.mixin;

import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.rendertype.RenderSetup;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;
import org.spongepowered.asm.mixin.gen.Invoker;

@Mixin(RenderType.class)
public interface RenderTypeAccessor {
    @Accessor("state") RenderSetup moddedmc$setup();
    @Invoker("create") static RenderType moddedmc$create(String name, RenderSetup setup) {
        throw new AssertionError();
    }
}
