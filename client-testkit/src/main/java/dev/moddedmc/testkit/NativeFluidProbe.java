package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import com.mojang.blaze3d.vertex.VertexConsumer;
import java.util.ArrayList;
import java.util.List;
import java.util.TreeSet;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.client.renderer.block.FluidRenderer;
import net.minecraft.client.renderer.chunk.ChunkSectionLayer;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.SectionPos;
import net.minecraft.data.AtlasIds;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.state.BlockState;

final class NativeFluidProbe implements VertexConsumer {
    private static final float EPSILON = 0.002f;
    private record Vertex(float x, float y, float z, int color, float u, float v) {
        float coordinate(Direction.Axis axis) {
            return switch (axis) { case X -> x; case Y -> y; case Z -> z; };
        }
    }

    private final List<Vertex> vertices = new ArrayList<>();

    static JsonObject surface(Minecraft mc, BlockPos pos, JsonObject expected) throws ReflectiveOperationException {
        var probe = new NativeFluidProbe();
        var layer = new ChunkSectionLayer[1];
        var hook = Class.forName("dev.moddedmc.companion.Companion").getMethod("tessellateNativeFluid",
                BlockAndTintGetter.class, BlockPos.class, BlockState.class, FluidRenderer.Output.class);
        boolean rendered = (boolean) hook.invoke(null, mc.level, pos, mc.level.getBlockState(pos),
                (FluidRenderer.Output) selected -> {
                    layer[0] = selected;
                    return probe;
                });
        if (!rendered || layer[0] != ChunkSectionLayer.TRANSLUCENT) {
            throw new AssertionError("Expected translucent native fluid at " + pos);
        }
        var faces = new TreeSet<String>();
        float min = Float.POSITIVE_INFINITY;
        float max = Float.NEGATIVE_INFINITY;
        String spriteId = Wire.string(expected, "top_sprite");
        var sprite = mc.getAtlasManager().getAtlasOrThrow(AtlasIds.BLOCKS).getSprite(Identifier.parse(spriteId));
        if (sprite.contents().name().toString().equals("minecraft:missingno") || !sprite.isAnimated()) {
            throw new AssertionError("Expected animated atlas sprite " + spriteId + " at " + pos);
        }
        int rgb = Wire.integer(expected, "rgb", 0, 0xffffff);
        for (int i = 0; i < probe.vertices.size(); i += 4) {
            var quad = probe.vertices.subList(i, i + 4);
            for (var direction : Direction.Plane.HORIZONTAL) {
                var axis = direction.getAxis();
                int base = SectionPos.sectionRelative(axis == Direction.Axis.X ? pos.getX() : pos.getZ());
                int boundary = base + (direction.getAxisDirection() == Direction.AxisDirection.POSITIVE ? 1 : 0);
                if (quad.stream().allMatch(v -> Math.abs(v.coordinate(axis) - boundary) < EPSILON)) {
                    faces.add(direction.getName());
                }
            }
            float baseY = SectionPos.sectionRelative(pos.getY());
            if (quad.stream().allMatch(v -> v.y() > baseY + EPSILON)) {
                for (var vertex : quad) {
                    if (vertex.u() < sprite.getU0() - 1e-6f || vertex.u() > sprite.getU1() + 1e-6f
                            || vertex.v() < sprite.getV0() - 1e-6f || vertex.v() > sprite.getV1() + 1e-6f
                            || (vertex.color() & 0xffffff) != rgb) {
                        throw new AssertionError("Wrong top sprite or tint at " + pos + " in " + vertex);
                    }
                    min = Math.min(min, vertex.y() - baseY);
                    max = Math.max(max, vertex.y() - baseY);
                }
            }
        }
        if (!Float.isFinite(min) || (max - min > EPSILON) != expected.get("sloped").getAsBoolean()) {
            throw new AssertionError("Unexpected native fluid top heights " + min + " to " + max + " at " + pos);
        }
        var observed = Wire.object("min_height", min, "max_height", max, "side_faces", faces,
                "top_sprite", sprite.contents().name().toString(), "rgb", rgb);
        if (!expected.get("side_faces").equals(observed.get("side_faces"))) {
            throw new AssertionError("Unexpected native fluid side faces at " + pos + " " + observed);
        }
        return observed;
    }

    @Override public void addVertex(float x, float y, float z, int color, float u, float v,
            int overlay, int light, float nx, float ny, float nz) {
        vertices.add(new Vertex(x, y, z, color, u, v));
    }

    @Override public VertexConsumer addVertex(float x, float y, float z) { throw new UnsupportedOperationException(); }
    @Override public VertexConsumer setColor(int r, int g, int b, int a) { return this; }
    @Override public VertexConsumer setColor(int color) { return this; }
    @Override public VertexConsumer setUv(float u, float v) { return this; }
    @Override public VertexConsumer setUv1(int u, int v) { return this; }
    @Override public VertexConsumer setUv2(int u, int v) { return this; }
    @Override public VertexConsumer setUv3(float u, float v) { return this; }
    @Override public VertexConsumer setNormal(float x, float y, float z) { return this; }
    @Override public VertexConsumer setLineWidth(float width) { return this; }
}
