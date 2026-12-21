package dev.moddedmc.companion;

import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.blaze3d.vertex.DefaultVertexFormat;
import com.mojang.renderpearl.api.buffers.GpuBuffer;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import com.mojang.renderpearl.api.commands.RenderPass;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.mojang.renderpearl.api.pipeline.PrimitiveTopology;
import com.mojang.blaze3d.pipeline.RenderPipeline;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import net.minecraft.client.renderer.BindGroupLayouts;
import net.minecraft.client.renderer.Projection;
import net.minecraft.client.renderer.ProjectionMatrixBuffer;
import net.minecraft.client.renderer.culling.Frustum;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.material.FogType;
import net.minecraft.world.phys.AABB;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.joml.Vector4f;

/**
 * Renders distant LOD clipmap tiles inside vanilla's main pass, after solid terrain. The tiles use their
 * own projection (far plane up to 48 km); the vertex shader squashes their depth behind all real terrain.
 */
public final class DistantTerrainRenderer {
    private static final int MAX_UPLOADS_PER_FRAME = 8;
    private static final float LOD_NEAR_PLANE = 8.0f;
    private static final float LOD_MIN_FAR_PLANE = 48_000.0f;
    private static final Matrix4f IDENTITY = new Matrix4f();

    private static RenderPipeline pipeline;
    private static final List<GpuTile> VISIBLE = new ArrayList<>();
    private static GpuBufferSlice projection;
    private static Projection lodProjection;
    private static ProjectionMatrixBuffer lodProjectionBuffer;
    private static final Map<DistantTerrain.TileKey, GpuTile> TILES = new HashMap<>();

    private record GpuTile(
            DistantTerrain.TileKey key,
            GpuBuffer vertexBuffer,
            int indexCount,
            AABB bounds) {}

    private DistantTerrainRenderer() {}

    static void register() {
        pipeline = RenderPipeline.builder()
                .withLocation(Identifier.parse("moddedmc:pipeline/distant_terrain"))
                .withVertexShader(Identifier.parse("moddedmc:core/distant_terrain"))
                .withFragmentShader(Identifier.parse("moddedmc:core/distant_terrain"))
                .withBindGroupLayout(BindGroupLayouts.PROJECTION)
                .withBindGroupLayout(BindGroupLayouts.DYNAMIC_TRANSFORMS)
                .withBindGroupLayout(BindGroupLayouts.FOG)
                .withVertexBinding(0, DefaultVertexFormat.POSITION_COLOR)
                .withPrimitiveTopology(PrimitiveTopology.QUADS)
                .withColorTargetState(new ColorTargetState(
                        Optional.empty(), ColorTargetState.WRITE_COLOR))
                .withDepthStencilState(DepthStencilState.DEFAULT)
                .withCull(true)
                .build();
    }

    public static boolean shouldRender(CameraRenderState camera) {
        if (DistantTerrain.consumePendingClear()) {
            clearTiles();
        }
        if (pipeline == null || !Companion.canUseDistantTerrainLod()) return false;
        if (DistantTerrain.configuredDistanceChunks() <= 0) return false;
        if (camera == null || !camera.initialized) return false;
        if (camera.fogType == FogType.LAVA || camera.fogType == FogType.POWDER_SNOW) return false;
        return !camera.entityRenderState.doesMobEffectBlockSky;
    }

    /** Uploads tiles and picks the visible ones. Runs before the main pass. */
    public static void prepare(CameraRenderState camera) {
        VISIBLE.clear();
        if (!shouldRender(camera)) return;

        uploadPendingTiles(camera.pos.x, camera.pos.z);
        if (TILES.isEmpty()) return;

        if (lodProjection == null) lodProjection = new Projection();
        if (lodProjectionBuffer == null) lodProjectionBuffer = new ProjectionMatrixBuffer("moddedmc distant terrain");

        float distBlocks = Math.max(512.0f, DistantTerrain.configuredDistanceChunks() * 16.0f);
        float farPlane = Math.max(LOD_MIN_FAR_PLANE, distBlocks * 1.5f);
        float m11 = camera.projectionMatrix.m11();
        float m00 = camera.projectionMatrix.m00();
        if (m11 <= 1e-4f || m00 <= 1e-4f) return;
        float fovDegrees = (float) Math.toDegrees(2.0 * Math.atan(1.0 / m11));
        float aspect = m11 / m00;
        lodProjection.setupPerspective(LOD_NEAR_PLANE, farPlane, fovDegrees, aspect, 1.0f);
        projection = lodProjectionBuffer.getBuffer(lodProjection);

        Matrix4f frustumProj = new Matrix4f().setPerspective(
                (float) Math.toRadians(fovDegrees), aspect, LOD_NEAR_PLANE, farPlane);
        var frustum = new Frustum(camera.viewRotationMatrix, frustumProj);
        frustum.prepare(camera.pos.x, camera.pos.y, camera.pos.z);

        double camX = camera.pos.x;
        double camY = camera.pos.y;
        double camZ = camera.pos.z;
        double innerSkip = Math.max(0.0, (DistantTerrain.nearViewDistance() - 1) * 16.0);
        double maxDist = distBlocks + 256.0;

        // Draw finer clipmap levels first so they establish Reverse-Z depth over coarser rings.
        for (var tile : TILES.values()) {
            double minX = tile.key().originBlockX();
            double maxX = minX + tile.key().spanBlocks();
            double minZ = tile.key().originBlockZ();
            double maxZ = minZ + tile.key().spanBlocks();
            double farDx = Math.max(Math.abs(minX - camX), Math.abs(maxX - camX));
            double farDz = Math.max(Math.abs(minZ - camZ), Math.abs(maxZ - camZ));
            if (innerSkip > 0.0 && farDx < innerSkip && farDz < innerSkip) continue;

            double nearDx = camX < minX ? minX - camX : (camX > maxX ? camX - maxX : 0.0);
            double nearDz = camZ < minZ ? minZ - camZ : (camZ > maxZ ? camZ - maxZ : 0.0);
            if (nearDx * nearDx + nearDz * nearDz > maxDist * maxDist) continue;
            if (!frustum.isVisible(tile.bounds())) continue;
            VISIBLE.add(tile);
        }
        if (VISIBLE.isEmpty()) return;
        VISIBLE.sort(Comparator.comparingInt(t -> t.key().level()));
        // Grow the shared index buffer now if a tile needs it.
        RenderSystem.getSequentialBuffer(PrimitiveTopology.QUADS)
                .getBuffer(VISIBLE.stream().mapToInt(GpuTile::indexCount).max().getAsInt());
    }

    public static void draw(RenderPass pass, CameraRenderState camera) {
        if (VISIBLE.isEmpty()) return;
        float distBlocks = Math.max(512.0f, DistantTerrain.configuredDistanceChunks() * 16.0f);
        float fogStart = distBlocks * 0.68f;
        float fogEnd = distBlocks * 1.02f;
        float skyBrightness = computeSkyBrightness(camera.fogData.color);
        Vector4f shaderParams = new Vector4f(fogStart, fogEnd, skyBrightness, 1.0f);

        var quadIndices = RenderSystem.getSequentialBuffer(PrimitiveTopology.QUADS);
        pass.setPipeline(RenderSystem.getCompiledPipeline(pipeline, pass.activeSubpass()));
        pass.setUniform("Projection", projection);
        for (var tile : VISIBLE) {
            Vector3f offset = new Vector3f(
                    (float) (tile.key().originBlockX() - camera.pos.x),
                    (float) (-camera.pos.y),
                    (float) (tile.key().originBlockZ() - camera.pos.z));
            GpuBufferSlice transform = RenderSystem.getDynamicUniforms()
                    .writeTransform(camera.viewRotationMatrix, shaderParams, offset, IDENTITY);
            pass.setUniform("DynamicTransforms", transform);
            pass.setVertexBuffer(0, tile.vertexBuffer().slice());
            pass.setIndexBuffer(quadIndices.getBuffer(tile.indexCount()), quadIndices.type());
            pass.drawIndexed(0, 0, tile.indexCount(), 1, 0);
        }
        // Later draws in this pass expect vanilla's projection.
        RenderSystem.bindDefaultUniforms(pass);
    }

    private static float computeSkyBrightness(Vector4f fogColor) {
        float luma = 0.299f * fogColor.x + 0.587f * fogColor.y + 0.114f * fogColor.z;
        float brightness = 0.26f + luma * 1.15f;
        return Math.max(0.26f, Math.min(1.0f, brightness));
    }

    private static void uploadPendingTiles(double camX, double camZ) {
        String currentDim = DistantTerrain.activeDimension();
        var device = RenderSystem.getDevice();
        for (int i = 0; i < MAX_UPLOADS_PER_FRAME; i++) {
            var built = DistantTerrain.pollReadyTile();
            if (built == null) break;
            if (!built.dimension().equals(currentDim)) continue;
            if (built.vertexCount() <= 0) continue;

            GpuBuffer vbo = device.createBuffer(
                    () -> "moddedmc lod " + built.key(),
                    GpuBuffer.USAGE_VERTEX,
                    built.vertices());
            int indexCount = (built.vertexCount() / 4) * 6;
            double x0 = built.key().originBlockX();
            double z0 = built.key().originBlockZ();
            double span = built.key().spanBlocks();
            var bounds = new AABB(x0, built.minY(), z0, x0 + span, built.maxY() + 1.0, z0 + span);
            GpuTile previous = TILES.put(built.key(), new GpuTile(built.key(), vbo, indexCount, bounds));
            if (previous != null) {
                previous.vertexBuffer().close();
            }
        }
        for (var evicted : DistantTerrain.evictFarthest(TILES, camX, camZ)) {
            evicted.vertexBuffer().close();
        }
    }

    private static void clearTiles() {
        for (var tile : TILES.values()) {
            tile.vertexBuffer().close();
        }
        TILES.clear();
        VISIBLE.clear();
    }

    public static void close() {
        clearTiles();
        if (lodProjectionBuffer != null) {
            lodProjectionBuffer.close();
            lodProjectionBuffer = null;
        }
        lodProjection = null;
    }
}
