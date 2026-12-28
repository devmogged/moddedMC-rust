package dev.moddedmc.companion.rig;

import com.geckolib.cache.model.BakedGeoModel;
import com.geckolib.cache.model.GeoBone;
import com.geckolib.cache.model.cuboid.CuboidGeoBone;
import com.geckolib.renderer.base.GeoRenderState;
import com.geckolib.renderer.base.RenderPassInfo;
import com.geckolib.util.RenderUtil;
import com.google.gson.JsonElement;
import com.google.gson.JsonParser;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.BitSet;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.resources.ResourceManager;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/** One optional, reload-scoped replacement for flat planes in a baked rig. */
final class RigMembraneRenderer {
    private static final Logger LOGGER = LoggerFactory.getLogger("moddedmc-companion");
    private static final int MAX_BYTES = 512 * 1024;
    private final Identifier id;
    private final BakedGeoModel model;
    private final RigSkinning skinning;
    private final Map<String, GeoBone> palette = new HashMap<>();
    // Empty sets mark ancestors along the path to a replaced cube.
    private final Map<GeoBone, BitSet> masks = new IdentityHashMap<>();
    private boolean reported;
    private int renderedSurfaces;

    static RigMembraneRenderer load(JsonElement value, ResourceManager resources, Identifier rig,
                                    BakedGeoModel model) {
        if (value == null) return null;
        try {
            if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isString())
                throw new IllegalArgumentException("Expected a membrane resource");
            var id = Identifier.parse(value.getAsString());
            if (!id.getNamespace().equals(rig.getNamespace()) || !id.getPath().startsWith("membranes/")
                    || !id.getPath().endsWith(".json") || id.getPath().contains(".."))
                throw new IllegalArgumentException("Invalid membrane resource");
            try (var in = resources.getResource(id).orElseThrow(() -> new IOException("Missing " + id)).open()) {
                var bytes = in.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IllegalArgumentException("Membrane too large");
                var json = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                return new RigMembraneRenderer(id, model, RigMembrane.parse(json));
            }
        } catch (IOException | RuntimeException error) {
            LOGGER.warn("Ignoring invalid membrane on rig {}: {}", rig, error.getMessage());
            return null;
        }
    }

    private RigMembraneRenderer(Identifier id, BakedGeoModel model, RigMembrane def) {
        this.id = id;
        this.model = model;
        for (var wing : def.wings()) {
            for (var name : wing.bones()) palette.put(name, bone(name));
            for (var plane : wing.planes()) {
                var owner = bone(plane.bone());
                if (!(owner instanceof CuboidGeoBone box) || plane.cubeIndex() >= box.cubes.length)
                    throw new IllegalArgumentException("No source cube on " + plane.bone());
                var size = box.cubes[plane.cubeIndex()].size();
                if (size.x != 0 && size.y != 0 && size.z != 0)
                    throw new IllegalArgumentException("Source cube is not flat on " + plane.bone());
                for (var node = owner; node != null; node = node.parent())
                    masks.computeIfAbsent(node, ignored -> new BitSet());
                masks.get(owner).set(plane.cubeIndex());
            }
        }
        this.skinning = new RigSkinning(def);
    }

    private GeoBone bone(String name) {
        return model.getBone(name).orElseThrow(() -> new IllegalArgumentException("Missing bone " + name));
    }

    boolean matches(BakedGeoModel candidate) {
        return candidate == model && !model.isMissingno();
    }

    void submit(RenderPassInfo<GeoRenderState> pass, OrderedSubmitNodeCollector collector, RenderType type) {
        int light = pass.packedLight(), overlay = pass.packedOverlay(), color = pass.renderColor();
        collector.submitCustomGeometry(pass.poseStack(), type, (root, out) -> {
            var stack = pass.poseStack();
            stack.pushPose();
            try {
                stack.last().set(root);
                pass.renderPosed(() -> {
                    renderedSurfaces = 0;
                    List<RigSkinning.Surface> mesh;
                    try {
                        mesh = prepare();
                    } catch (RuntimeException error) {
                        if (!reported) LOGGER.warn("Cannot pose membrane {}: {}", id, error.getMessage());
                        reported = true;
                        mesh = List.of();
                    }
                    if (mesh.isEmpty()) {
                        model.render(pass, out, light, overlay, color);
                        return;
                    }
                    for (var node : model.topLevelBones())
                        drawBone(pass, node, out, light, overlay, color);
                    emit(mesh, root, out, light, overlay, color);
                    renderedSurfaces = mesh.size();
                    if (!reported) {
                        reported = true;
                        if ("1".equals(System.getenv("MODDEDMC_TESTKIT_RIGS")))
                            LOGGER.info("Rendered membrane {} with {} surfaces", id, mesh.size());
                    }
                });
            } finally {
                stack.popPose();
            }
        });
    }

    private List<RigSkinning.Surface> prepare() {
        var scratch = new PoseStack();
        var current = new HashMap<String, Matrix4f>();
        for (var entry : palette.entrySet()) {
            scratch.pushPose();
            RenderUtil.transformToBone(scratch, entry.getValue());
            // GeckoLib uses blocks. The bind poses use model units.
            current.put(entry.getKey(), new Matrix4f().scaling(16f).mul(scratch.last().pose()).scale(1f / 16f));
            scratch.popPose();
        }
        var mesh = skinning.prepare(current);
        for (var surface : mesh) {
            if (surface.quads().length == 0) return List.of();
        }
        return mesh;
    }

    private void drawBone(RenderPassInfo<GeoRenderState> pass, GeoBone node, VertexConsumer out,
                          int light, int overlay, int color) {
        BitSet mask = masks.get(node);
        if (mask == null) {
            node.positionAndRender(pass, out, light, overlay, color);
            return;
        }
        var stack = pass.poseStack();
        stack.pushPose();
        try {
            RenderUtil.prepMatrixForBoneAndUpdateListeners(stack, node, pass);
            if (mask.isEmpty()) {
                node.render(pass, stack, out, light, overlay, color);
            } else if (node.frameSnapshot == null || !node.frameSnapshot.isHidden()) {
                var cubes = ((CuboidGeoBone) node).cubes;
                for (int i = 0; i < cubes.length; i++) {
                    if (mask.get(i)) continue;
                    stack.pushPose();
                    try {
                        cubes[i].render(stack, out, light, overlay, color);
                    } finally {
                        stack.popPose();
                    }
                }
            }
            if (node.frameSnapshot == null || !node.frameSnapshot.areChildrenHidden()) {
                for (var child : node.children()) drawBone(pass, child, out, light, overlay, color);
            }
        } finally {
            stack.popPose();
        }
    }

    private static void emit(List<RigSkinning.Surface> surfaces, PoseStack.Pose pose, VertexConsumer out,
                             int light, int overlay, int color) {
        var point = new Vector3f();
        var normal = new Vector3f();
        for (var surface : surfaces) {
            float[] xyz = surface.xyz(), uv = surface.plane().uvs(), normals = surface.normals();
            for (int k = 0; k < surface.quads().length; k++) {
                int v = surface.quads()[k];
                point.set(xyz[3 * v], xyz[3 * v + 1], xyz[3 * v + 2]);
                normal.set(normals[3 * k], normals[3 * k + 1], normals[3 * k + 2]);
                pose.pose().transformPosition(point);
                pose.normal().transform(normal).normalize();
                out.addVertex(point.x, point.y, point.z, color, uv[2 * v], uv[2 * v + 1],
                        overlay, light, normal.x, normal.y, normal.z);
            }
        }
    }
}
