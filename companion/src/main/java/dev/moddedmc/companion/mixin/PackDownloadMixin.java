package dev.moddedmc.companion.mixin;

import com.google.common.hash.HashCode;
import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import com.llamalad7.mixinextras.sugar.Local;
import com.llamalad7.mixinextras.sugar.Share;
import com.llamalad7.mixinextras.sugar.ref.LocalBooleanRef;
import dev.moddedmc.companion.Companion;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.util.zip.GZIPInputStream;
import net.minecraft.util.HttpUtil;
import org.slf4j.LoggerFactory;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(HttpUtil.class)
abstract class PackDownloadMixin {
    @WrapOperation(method = "downloadFile", at = @At(value = "INVOKE",
            target = "Ljava/net/HttpURLConnection;getInputStream()Ljava/io/InputStream;"))
    private static InputStream moddedmc$packStream(HttpURLConnection connection, Operation<InputStream> original,
            @Local(argsOnly = true) HashCode hash, @Share("gzip") LocalBooleanRef gzip) throws IOException {
        if (hash == null || !Companion.isFallbackZip(hash.toString())
                || connection.getRequestProperty("Accept-Encoding") != null) return original.call(connection);
        connection.setRequestProperty("Accept-Encoding", "gzip");
        InputStream stream = original.call(connection);
        if (!"gzip".equalsIgnoreCase(connection.getContentEncoding())) return stream;
        try {
            GZIPInputStream decoded = new GZIPInputStream(stream, 64 * 1024);
            gzip.set(true);
            LoggerFactory.getLogger("moddedmc-companion").info("Downloading gzip resource pack ({} wire bytes)",
                    connection.getContentLengthLong());
            return decoded;
        } catch (IOException error) {
            stream.close();
            throw error;
        }
    }

    // Vanilla counts, bounds and hashes the decoded bytes, including on a cache miss.
    @ModifyExpressionValue(method = "downloadFile", at = @At(value = "INVOKE",
            target = "Ljava/net/HttpURLConnection;getContentLengthLong()J"))
    private static long moddedmc$zipSize(long size, @Local HttpURLConnection connection,
            @Share("gzip") LocalBooleanRef gzip) {
        return gzip.get() ? connection.getHeaderFieldLong("X-Uncompressed-Content-Length", -1) : size;
    }
}
