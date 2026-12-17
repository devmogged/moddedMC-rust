package dev.moddedmc.companion;

import io.netty.buffer.ByteBuf;
import io.netty.channel.ChannelHandlerContext;
import io.netty.handler.codec.ByteToMessageDecoder;
import io.netty.handler.codec.DecoderException;
import java.io.ByteArrayOutputStream;
import java.util.List;
import java.util.zip.DataFormatException;
import java.util.zip.Inflater;

/**
 * Inflates a persistent-window raw DEFLATE stream (RFC 1951, no zlib header) negotiated via
 * {@link Protocol#STREAM_COMPRESSION}. Sits immediately before {@code splitter} so the inflated
 * bytes feed directly into Minecraft's {@code Varint21FrameDecoder}.
 */
public final class StreamInflateDecoder extends ByteToMessageDecoder {
    public static final String HANDLER_NAME = "moddedmc_stream_inflate";
    private static final int SCRATCH_BYTES = 16 * 1024;

    private final Inflater inflater = new Inflater(true);
    private byte[] inputScratch = new byte[4096];
    private final byte[] outputScratch = new byte[SCRATCH_BYTES];

    @Override
    protected void decode(ChannelHandlerContext ctx, ByteBuf in, List<Object> out) {
        int readable = in.readableBytes();
        if (readable <= 0) {
            return;
        }
        if (inputScratch.length < readable) {
            inputScratch = new byte[Math.max(readable, inputScratch.length * 2)];
        }
        in.readBytes(inputScratch, 0, readable);
        inflater.setInput(inputScratch, 0, readable);

        ByteBuf inflated = null;
        try {
            while (!inflater.needsInput() && !inflater.finished()) {
                int produced = inflater.inflate(outputScratch);
                if (produced > 0) {
                    if (inflated == null) {
                        inflated = ctx.alloc().buffer(Math.max(produced, readable * 2));
                    }
                    inflated.writeBytes(outputScratch, 0, produced);
                } else if (inflater.needsDictionary()) {
                    throw new DecoderException("Unexpected DEFLATE preset dictionary in Play stream");
                } else {
                    break;
                }
            }
            if (inflater.finished()) {
                throw new DecoderException("Unexpected end of raw DEFLATE Play stream");
            }
            if (inflated != null) {
                out.add(inflated);
                inflated = null;
            }
        } catch (DataFormatException e) {
            throw new DecoderException("Invalid raw DEFLATE Play stream", e);
        } finally {
            if (inflated != null) {
                inflated.release();
            }
        }
    }

    @Override
    protected void handlerRemoved0(ChannelHandlerContext ctx) {
        inflater.end();
    }

    static byte[] inflateChunksForTest(byte[]... chunks) throws DataFormatException {
        var inf = new Inflater(true);
        var scratch = new byte[SCRATCH_BYTES];
        var out = new ByteArrayOutputStream();
        try {
            for (byte[] chunk : chunks) {
                inf.setInput(chunk);
                while (!inf.needsInput() && !inf.finished()) {
                    int n = inf.inflate(scratch);
                    if (n > 0) {
                        out.write(scratch, 0, n);
                    } else if (inf.needsDictionary()) {
                        throw new DataFormatException("Unexpected dictionary");
                    } else {
                        break;
                    }
                }
            }
            return out.toByteArray();
        } finally {
            inf.end();
        }
    }
}
