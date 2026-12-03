package dev.moddedmc.testkit.reference.mixin;

import dev.moddedmc.testkit.reference.SectionBufferPoolCapacity;
import java.util.List;
import net.minecraft.client.renderer.SectionBufferBuilderPack;
import net.minecraft.client.renderer.SectionBufferBuilderPool;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** The free count alone cannot identify ongoing section compilations. */
@Mixin(SectionBufferBuilderPool.class)
public abstract class SectionBufferPoolMixin implements SectionBufferPoolCapacity {
    @Unique private int testkit$capacity;

    @Inject(method = "<init>", at = @At("TAIL"))
    private void testkit$recordCapacity(List<SectionBufferBuilderPack> buffers, CallbackInfo ci) {
        testkit$capacity = buffers.size();
    }

    @Override public int testkit$capacity() { return testkit$capacity; }
}
