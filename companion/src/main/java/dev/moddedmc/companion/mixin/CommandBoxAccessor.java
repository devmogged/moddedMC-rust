package dev.moddedmc.companion.mixin;

import com.mojang.brigadier.CommandDispatcher;
import net.minecraft.commands.CommandBox;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;

/** The command tree the server sent; companion features look for their own command in it. */
@Mixin(CommandBox.class)
public interface CommandBoxAccessor {
    @Accessor("dispatcher") CommandDispatcher<?> moddedmc$dispatcher();
}
