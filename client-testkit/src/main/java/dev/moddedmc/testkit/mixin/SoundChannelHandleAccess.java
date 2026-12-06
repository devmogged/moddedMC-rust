package dev.moddedmc.testkit.mixin;

import com.mojang.blaze3d.audio.Channel;
import net.minecraft.client.sounds.ChannelAccess.ChannelHandle;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;

@Mixin(ChannelHandle.class)
public interface SoundChannelHandleAccess {
    @Accessor("channel")
    Channel testkitChannel();
}
