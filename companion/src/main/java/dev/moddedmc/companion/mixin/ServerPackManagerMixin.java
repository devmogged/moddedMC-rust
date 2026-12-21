package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.PackCache;
import java.nio.file.Path;
import java.util.Collection;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import net.minecraft.client.resources.server.ServerPackManager;
import net.minecraft.client.resources.server.DownloadQueue;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ServerPackManager.class)
abstract class ServerPackManagerMixin {
    @Shadow @Final private List<?> packs;
    @Unique private Set<Path> moddedmc$beforeCleanup;

    @Unique
    private Set<Path> moddedmc$paths() {
        var paths = new HashSet<Path>();
        for (Object pack : packs) {
            Path path = ((ServerPackDataAccessor) pack).moddedmc$getPath();
            if (path != null) paths.add(path);
        }
        return paths;
    }

    @Inject(method = "cleanupRemovedPacks", at = @At("HEAD"))
    private void moddedmc$beforeCleanup(CallbackInfo ci) {
        moddedmc$beforeCleanup = moddedmc$paths();
    }

    @Inject(method = "cleanupRemovedPacks", at = @At("RETURN"))
    private void moddedmc$afterCleanup(CallbackInfo ci) {
        moddedmc$beforeCleanup.removeAll(moddedmc$paths());
        moddedmc$beforeCleanup.forEach(PackCache::releaseDownload);
        moddedmc$beforeCleanup = null;
    }

    @Inject(method = "onDownload", at = @At("RETURN"))
    private void moddedmc$afterDownload(Collection<?> requested, DownloadQueue.BatchResult result, CallbackInfo ci) {
        // A pack can be removed while its asynchronous download is still pending.
        var retained = moddedmc$paths();
        for (Path path : result.downloaded().values()) {
            if (!retained.contains(path)) PackCache.releaseDownload(path);
        }
    }
}
