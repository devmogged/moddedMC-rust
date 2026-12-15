package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.chunk.ChunkSectionLayer;
import net.minecraft.client.renderer.chunk.CompiledSectionMesh;
import net.minecraft.core.SectionPos;
import net.minecraft.world.level.ChunkPos;
import java.util.concurrent.atomic.AtomicInteger;

/** Client-thread terrain observations and test-only capture state. */
public final class CaptureState {
    private CaptureState() {}
    public static volatile boolean hideHud;
    public static volatile boolean showHitboxes;
    private static final AtomicInteger activeCompiles = new AtomicInteger();
    public static void compileStarted() { activeCompiles.incrementAndGet(); }
    public static void compileFinished() { activeCompiles.decrementAndGet(); }

    static JsonObject terrain(Minecraft mc) {
        var camera = mc.gameRenderer.mainCamera();
        var renderer = mc.levelRenderer;
        var dispatcher = renderer.sectionRenderDispatcher();
        if (mc.level == null || !camera.isInitialized() || dispatcher == null || renderer.viewArea() == null)
            return Wire.object("ready", false, "reason", "world or renderer not initialized");
        var center = ChunkPos.containing(camera.blockPosition());
        var light = mc.level.getChunkSource().getLightEngine();
        int missingChunks = 0, unlitChunks = 0;
        for (int z = center.z()-1; z <= center.z()+1; z++)
            for (int x = center.x()-1; x <= center.x()+1; x++) {
                if (!mc.level.hasChunk(x, z)) missingChunks++;
                else if (!light.lightOnInColumn(SectionPos.getZeroNode(x,z))) unlitChunks++;
            }
        int pending = 0, visible = 0;
        var stalled = new com.google.gson.JsonArray();
        // Inspect visible sections in addition to the vanilla queue predicate:
        // a queue can be empty while compilation/uploads are still in flight.
        for (var section : renderer.visibleSections()) {
            visible++;
            var mesh = section.getSectionMesh();
            if (mesh == CompiledSectionMesh.UNCOMPILED) {
                pending++;
                if (stalled.size() < 8) {
                    var pos = SectionPos.of(section.getSectionNode());
                    int absent = 0, unlit = 0;
                    for (int z = pos.z()-1; z <= pos.z()+1; z++)
                        for (int x = pos.x()-1; x <= pos.x()+1; x++) {
                            if (!mc.level.hasChunk(x, z)) absent++;
                            else if (!light.lightOnInColumn(SectionPos.getZeroNode(x, z))) unlit++;
                        }
                    stalled.add(Wire.object("section", pos.toShortString(), "absent", absent, "unlit", unlit));
                }
                continue;
            }
            if (mesh instanceof CompiledSectionMesh compiled) {
                for (var layer : ChunkSectionLayer.values()) {
                    if (!compiled.isEmpty(layer) &&
                        (!compiled.isVertexBufferUploaded(layer) || !compiled.isIndexBufferUploaded(layer))) {
                        pending++;
                        if (stalled.size() < 8)
                            stalled.add(Wire.object("upload", layer.toString(),
                                "section", SectionPos.of(section.getSectionNode()).toShortString()));
                        break;
                    }
                }
            }
        }
        boolean complete = renderer.hasRenderedAllSections();
        boolean lightWork = light.hasLightWork();
        int compiling = activeCompiles.get();
        boolean ready = complete && missingChunks == 0 && unlitChunks == 0 &&
            !lightWork && visible > 0 && pending == 0 && compiling == 0 && mc.gui.overlay() == null;
        return Wire.object("ready", ready, "terrain_complete", complete,
            "compile_queue", dispatcher.getCompileQueueSize(), "active_compiles", compiling, "visible_sections", visible,
            "pending_sections", pending, "missing_nearby_chunks", missingChunks,
            "unlit_nearby_chunks", unlitChunks, "light_work", lightWork,
            "overlay", mc.gui.overlay() != null, "stalled", stalled);
    }
}
