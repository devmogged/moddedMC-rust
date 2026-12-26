package dev.moddedmc.testkit.mixin;

import net.minecraft.client.InputType;
import net.minecraft.client.Minecraft;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;

/** Avoid the SDL visibility changes made by Minecraft.setLastInputType. */
@Mixin(Minecraft.class)
public interface MouseInputAccess {
    @Accessor("lastInputType") void testkitInputType(InputType type);
}
