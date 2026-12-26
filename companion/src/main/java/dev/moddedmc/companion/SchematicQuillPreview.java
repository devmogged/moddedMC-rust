package dev.moddedmc.companion;

import com.mojang.blaze3d.vertex.PoseStack;
import java.util.List;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Mth;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.item.context.BlockPlaceContext;
import net.minecraft.world.item.context.UseOnContext;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;

/** Owner-local Quill outline, driven by actual accepted server corners. */
final class SchematicQuillPreview {
    private static final Identifier QUILL = Identifier.parse("create:schematic_and_quill");
    private static final Identifier CHECKER = Identifier.parse("create:textures/special/checkerboard.png");
    private static final Identifier BLANK = Identifier.parse("moddedmc:textures/misc/quill_outline_white.png");
    private static final String SNAPSHOT = "schematic_quill/snapshot";
    private static final String PREVIEW = "schematic_quill/preview_";
    private static final int FADE_TICKS = 8;
    private static volatile Draw visible;

    enum Stage { RANGE, FIRST, VOLUME }
    record Receipt(Stage stage, int range, AABB bounds) {}
    record Draw(AABB previous, AABB current, AABB target, Direction selected, int fade) {
        float alpha(float partial) {
            if (fade >= 0) return 1;
            int previousTick = fade + 1;
            float before = previousTick >= 0 ? 1 : 1 + previousTick / (float) FADE_TICKS;
            float after = 1 + fade / (float) FADE_TICKS;
            float sample = Mth.lerp(partial, before, after);
            return sample * sample * sample;
        }
    }

    private SchematicQuillPreview() {}

    static boolean snapshotKey(Identifier key) {
        return key.getNamespace().equals("create") && key.getPath().equals(SNAPSHOT);
    }

    static boolean renderedKey(Identifier key) {
        return key.getNamespace().equals("create") && key.getPath().startsWith(PREVIEW);
    }

    static boolean edgeKey(Identifier key) {
        return renderedKey(key) && key.getPath().equals(PREVIEW + "edges");
    }

    static boolean outerFaceKey(Identifier key) {
        return renderedKey(key) && (key.getPath().equals(PREVIEW + "faces_outer")
                || key.getPath().equals(PREVIEW + "highlight_outer"));
    }

    static Receipt decode(Identifier key, PrivateMeshes.Geometry mesh) {
        if (!snapshotKey(key) || !BLANK.equals(mesh.texture()) || mesh.flags() != 0
                || (mesh.color() & 0xffff0000) != 0 || mesh.quads().size() != 6)
            return null;
        Stage stage = switch ((mesh.color() >>> 8) & 255) {
            case 1 -> Stage.RANGE;
            case 2 -> Stage.FIRST;
            case 3 -> Stage.VOLUME;
            default -> null;
        };
        int distance = mesh.color() & 255;
        if (stage == null || distance < 1 || distance > 100) return null;
        double[] lo = {mesh.origin().x, mesh.origin().y, mesh.origin().z};
        double[] hi = {0, 0, 0};
        for (int axis = 0; axis < 3; axis++)
            if (!Double.isFinite(lo[axis]) || lo[axis] != Math.rint(lo[axis])) return null;
        for (var quad : mesh.quads()) {
            for (var vertex : quad.vertices()) {
                double[] point = {vertex.x(), vertex.y(), vertex.z()};
                for (int axis = 0; axis < 3; axis++) {
                    if (!Double.isFinite(point[axis]) || point[axis] < 0
                            || point[axis] != Math.rint(point[axis])) return null;
                    hi[axis] = Math.max(hi[axis], point[axis]);
                }
            }
        }
        for (double side : hi)
            if (side < 1 || side > 256 || (stage != Stage.VOLUME && side != 1)) return null;
        var local = new AABB(0, 0, 0, hi[0], hi[1], hi[2]);
        // The carrier must be exactly the six ordinary outward box faces,
        // not a general arbitrary mesh interpreted as selected corners.
        int index = 0;
        for (Direction face : new Direction[] {Direction.DOWN, Direction.UP, Direction.NORTH,
                Direction.SOUTH, Direction.WEST, Direction.EAST}) {
            var actual = mesh.quads().get(index++);
            var expected = SchematicQuillGeometry.face(local, face, false);
            if (!actual.vertices().equals(expected.vertices()) || Math.abs(actual.nx() - expected.nx()) > 1e-5f
                    || Math.abs(actual.ny() - expected.ny()) > 1e-5f
                    || Math.abs(actual.nz() - expected.nz()) > 1e-5f
                    || actual.lightSample() != null) return null;
        }
        return new Receipt(stage, distance, new AABB(lo[0], lo[1], lo[2],
                lo[0] + hi[0], lo[1] + hi[1], lo[2] + hi[2]));
    }

    static void reset() {
        visible = null;
    }

    private static boolean active(Minecraft client) {
        return Companion.negotiated() && client.level != null && client.player != null
                && client.player.isAlive() && client.gui.screen() == null
                && QUILL.equals(client.player.getMainHandItem().get(DataComponents.ITEM_MODEL));
    }

    private static BlockPos cursor(Minecraft client, int range) {
        var player = client.player;
        if (player == null || client.level == null) return null;
        if (client.hasControlDown()) {
            float partial = client.getDeltaTracker().getGameTimeDeltaPartialTick(false);
            return BlockPos.containing(player.getEyePosition(partial).add(player.getLookAngle().scale(range)));
        }
        var eye = player.getEyePosition();
        var target = SchematicQuillGeometry.target(eye, player.getYRot(), player.getXRot(), 75);
        var trace = client.level.clip(new ClipContext(eye, target, ClipContext.Block.COLLIDER,
                ClipContext.Fluid.NONE, player));
        if (trace.getType() != HitResult.Type.BLOCK) return null;
        var hit = trace.getBlockPos();
        boolean replaceable = client.level.getBlockState(hit)
                .canBeReplaced(new BlockPlaceContext(new UseOnContext(player, InteractionHand.MAIN_HAND, trace)));
        return trace.getDirection().getAxis() == Direction.Axis.Y && !replaceable
                ? hit.relative(trace.getDirection()) : hit;
    }

    static void tick(Minecraft client, Receipt receipt) {
        AABB target = null;
        Direction selected = null;
        // A new client on a prior Host must not display a guessed capture.
        if (receipt != null && active(client)) {
            var player = client.player;
            if (receipt.stage() == Stage.VOLUME) {
                target = receipt.bounds();
                var eye = player.getEyePosition();
                var end = SchematicQuillGeometry.target(eye, player.getYRot(), player.getXRot(), 70);
                selected = SchematicQuillGeometry.pointedFace(target, eye, end,
                        client.gameRenderer.mainCamera().position());
            } else {
                BlockPos cursor = cursor(client, receipt.range());
                if (receipt.stage() == Stage.FIRST) {
                    var first = BlockPos.containing(receipt.bounds().minX, receipt.bounds().minY, receipt.bounds().minZ);
                    target = SchematicQuillGeometry.selection(first, cursor == null ? first : cursor);
                } else if (cursor != null) {
                    target = SchematicQuillGeometry.selection(cursor, cursor);
                }
            }
        }
        var last = visible;
        if (target != null) {
            visible = last == null ? new Draw(target, target, target, selected, 0)
                    : new Draw(last.current(), SchematicQuillGeometry.interpolate(last.current(), target, .5f),
                    target, selected, 0);
        } else if (last != null) {
            int fade = last.fade() - 1;
            visible = fade < -FADE_TICKS ? null
                    : new Draw(last.current(), SchematicQuillGeometry.interpolate(last.current(), last.target(), .5f),
                    last.target(), last.selected(), fade);
        }
    }

    static void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
        var draw = visible;
        var client = Minecraft.getInstance();
        if (draw == null || !Companion.negotiated() || client.level == null || camera.pos == null) return;
        float partial = client.getDeltaTracker().getGameTimeDeltaPartialTick(false);
        float alpha = draw.alpha(partial);
        if (alpha < 1 / 8f || client.getResourceManager().getResource(BLANK).isEmpty()) return;
        AABB raw = SchematicQuillGeometry.interpolate(draw.previous(), draw.current(), partial);
        boolean inside = raw.contains(camera.pos);
        AABB inflated = raw.inflate(inside ? -SchematicQuillGeometry.INFLATE : SchematicQuillGeometry.INFLATE);
        var origin = new Vec3(raw.minX, raw.minY, raw.minZ);
        var relative = inflated.move(-origin.x, -origin.y, -origin.z);
        boolean intermediate = partial > 0 && partial < 1 && !draw.previous().equals(draw.current());
        String side = inside ? "_inside" : "_outer";
        // The checker remains owner-supplied release art. Without it the
        // exact neutral solid line geometry stays useful, with no fake faces.
        if (client.getResourceManager().getResource(CHECKER).isPresent()) {
            submitFrame(PREVIEW + "faces" + side, CHECKER, origin, alpha / 2,
                    SchematicQuillGeometry.faces(relative, draw.selected(), false), intermediate, pose, collector, camera);
            submitFrame(PREVIEW + "highlight" + side, CHECKER, origin, alpha,
                    SchematicQuillGeometry.faces(relative, draw.selected(), true), intermediate, pose, collector, camera);
        }
        submitFrame(PREVIEW + "edges", BLANK, origin, alpha,
                SchematicQuillGeometry.edges(relative, SchematicQuillGeometry.EDGE_WIDTH * alpha),
                intermediate, pose, collector, camera);
    }

    private static void submitFrame(String key, Identifier texture, Vec3 origin, float alpha,
            List<PrivateMeshes.Quad> quads, boolean intermediate, PoseStack pose,
            SubmitNodeCollector collector, CameraRenderState camera) {
        if (quads.isEmpty()) return;
        int color = 0x6886c5 | (Math.clamp((int) (alpha * 255), 0, 255) << 24);
        int[][] light = new int[quads.size()][4];
        for (int[] quad : light) java.util.Arrays.fill(quad, 0xF000F0);
        var geometry = new PrivateMeshes.Geometry(texture, origin, color, 0, quads);
        new PrivateMeshes.Frame(Identifier.fromNamespaceAndPath("create", key), geometry, light, intermediate)
                .submit(pose, collector, camera);
    }
}
