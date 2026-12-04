package dev.moddedmc.testkit.reference;

import com.google.gson.JsonObject;
import dev.moddedmc.testkit.reference.mixin.LevelRendererAccess;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.chunk.SectionRenderDispatcher;
import net.minecraft.core.SectionPos;
import net.minecraft.world.level.ChunkPos;

/** Minecraft 1.21.1 terrain readiness, sampled only on the client thread. */
final class ReferenceCaptureState {
    private ReferenceCaptureState() {}

    static JsonObject terrain(Minecraft client) {
        var camera = client.gameRenderer.getMainCamera();
        var renderer = client.levelRenderer;
        var dispatcher = renderer.getSectionRenderDispatcher();
        if (client.level == null || !camera.isInitialized() || dispatcher == null) {
            return ReferenceClientCommands.obj("ready", false, "reason", "world or renderer not initialized");
        }
        var center = new ChunkPos(camera.getBlockPosition());
        int sectionY = SectionPos.blockToSectionCoord(camera.getBlockPosition().getY());
        var light = client.level.getLightEngine();
        int missing = 0, unlit = 0;
        for (int z = center.z - 1; z <= center.z + 1; z++) {
            for (int x = center.x - 1; x <= center.x + 1; x++) {
                if (!client.level.hasChunk(x, z)) missing++;
                else if (!light.lightOnInSection(SectionPos.of(x, sectionY, z))) unlit++;
            }
        }
        int visible = 0, pending = 0;
        for (var section : ((LevelRendererAccess) renderer).testkit$visibleSections()) {
            visible++;
            // In 1.21.1 the rebuild task publishes CompiledSection only after
            // all of its vertex-buffer upload futures complete.
            if (section.getCompiled() == SectionRenderDispatcher.CompiledSection.UNCOMPILED || section.isDirty()) pending++;
        }
        boolean complete = renderer.hasRenderedAllSections();
        boolean lightWork = light.hasLightWork();
        boolean overlay = client.getOverlay() != null;
        var pool = client.renderBuffers().sectionBufferPool();
        int compiling = ((SectionBufferPoolCapacity)pool).testkit$capacity() - pool.getFreeBufferCount();
        boolean ready = complete && missing == 0 && unlit == 0 && !lightWork && visible > 0 && pending == 0 && compiling == 0 && !overlay;
        return ReferenceClientCommands.obj("ready", ready, "terrain_complete", complete,
                "compile_queue", dispatcher.getToBatchCount(), "upload_queue", dispatcher.getToUpload(), "active_compiles", compiling,
                "visible_sections", visible, "pending_sections", pending, "missing_nearby_chunks", missing,
                "unlit_nearby_chunks", unlit, "light_work", lightWork, "overlay", overlay);
    }
}
