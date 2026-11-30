package dev.moddedmc.companion.mixin;

import java.util.List;
import net.minecraft.client.KeyMapping;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;

@Mixin(KeyMapping.Category.class)
public interface KeyCategoryAccessor {
    @Accessor("SORT_ORDER")
    static List<KeyMapping.Category> moddedmc$getSortOrder() { throw new AssertionError(); }
}
