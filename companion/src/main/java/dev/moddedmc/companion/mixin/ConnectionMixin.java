package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.StreamInflateDecoder;
import io.netty.channel.Channel;
import io.netty.channel.ChannelPipeline;
import net.minecraft.network.Connection;
import net.minecraft.network.ConnectionProtocol;
import net.minecraft.network.HandlerNames;
import net.minecraft.network.PacketListener;
import net.minecraft.network.ProtocolInfo;
import net.minecraft.network.protocol.PacketFlow;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Connection.class)
abstract class ConnectionMixin {
    @Shadow
    private Channel channel;

    @Shadow
    @Final
    private PacketFlow receiving;

    @Shadow
    public abstract boolean isMemoryConnection();

    @Inject(method = "setupInboundProtocol", at = @At("RETURN"))
    private <T extends PacketListener> void moddedmc$configureStreamInflation(
            ProtocolInfo<T> protocolInfo, T listener, CallbackInfo ci) {
        if (this.receiving != PacketFlow.CLIENTBOUND || this.isMemoryConnection() || this.channel == null) {
            return;
        }
        boolean enable = protocolInfo.id() == ConnectionProtocol.PLAY && Companion.canUseStreamCompression();
        Runnable update = () -> {
            ChannelPipeline pipeline = this.channel.pipeline();
            if (enable) {
                if (pipeline.get(HandlerNames.DECOMPRESS) != null) {
                    pipeline.remove(HandlerNames.DECOMPRESS);
                }
                if (pipeline.get(StreamInflateDecoder.HANDLER_NAME) == null
                        && pipeline.get(HandlerNames.SPLITTER) != null) {
                    pipeline.addBefore(
                            HandlerNames.SPLITTER,
                            StreamInflateDecoder.HANDLER_NAME,
                            new StreamInflateDecoder());
                }
            } else if (pipeline.get(StreamInflateDecoder.HANDLER_NAME) != null) {
                pipeline.remove(StreamInflateDecoder.HANDLER_NAME);
            }
        };
        if (this.channel.eventLoop().inEventLoop()) {
            update.run();
        } else {
            this.channel.eventLoop().submit(update).syncUninterruptibly();
        }
    }
}
