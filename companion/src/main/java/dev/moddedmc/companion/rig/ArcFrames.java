package dev.moddedmc.companion.rig;

import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.blaze3d.vertex.PoseStack;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.ListTag;
import net.minecraft.util.RandomSource;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.phys.Vec3;

/** Pack-defined lightning and textured ribbons on an ordinary item display.
 *  The server supplies the segment and layer styles; rendering needs no GeckoLib. */
public final class ArcFrames {
    private static final RigFrame HIDDEN = (pose, collector, camera) -> {};
    private ArcFrames() {}

    record Window(float start, float end, float pulse, float alpha) {}
    record Layer(float scale, float width, float jitter, float r, float g, float b, float alpha) {}

    public static RigFrame extract(ItemDisplay display, float delta) {
        var state = display.itemRenderState();
        if (state == null) return null;
        var data = state.itemStack().get(DataComponents.CUSTOM_DATA);
        if (data == null) return null;
        var tag = data.copyTag();
        var decal = tag.getCompound("moddedmc:decal").orElse(null);
        if (decal != null) return decalFrame(display, delta, decal);
        var impact = tag.getCompound("moddedmc:impact").orElse(null);
        if (impact != null) return impactFrame(display, delta, impact);
        var wake = tag.getCompound("moddedmc:water_wake").orElse(null);
        if (wake != null) return waterWakeFrame(display, delta, wake);
        var ring = tag.getCompound("moddedmc:oriented_ring").orElse(null);
        if (ring != null) return ringFrame(display, delta, ring);
        var ribbon = tag.getCompound("moddedmc:ribbon").orElse(null);
        if (ribbon != null) return textureFrame(display, delta, ribbon);
        var arc = tag.getCompound("moddedmc:arc").orElse(null);
        if (arc == null) return null;
        Vec3 segment = new Vec3(arc.getFloatOr("x", 0), arc.getFloatOr("y", 0), arc.getFloatOr("z", 0));
        double length = segment.length();
        if (!Double.isFinite(length) || length < 0.001 || length > 256) return HIDDEN;
        int lifetime = arc.getIntOr("lifetime", 0);
        if (lifetime < 1 || lifetime > 200) return HIDDEN;
        float scale = arc.getFloatOr("scale", 1);
        if (!Float.isFinite(scale) || scale < 0.1f || scale > 2) return HIDDEN;
        boolean grow = arc.getIntOr("grow", 0) != 0;
        var layers = readLayers(arc);
        if (layers.isEmpty()) return HIDDEN;
        int tick = display.tickCount;
        Window window = window(tick + delta, lifetime, grow);
        if (window.end <= window.start || window.alpha <= 0.01f) return HIDDEN;
        long seed = Integer.toUnsignedLong(arc.getIntOr("seed", 0)) + (grow ? 0 : tick * 31L);
        Vec3 start = segment.scale(-0.5), end = segment.scale(0.5);
        return (pose, collector, camera) -> collector.submitCustomGeometry(pose, RenderTypes.lightning(),
                (matrix, vertices) -> {
                    for (int i = 0; i < layers.size(); i++) {
                        renderLayer(matrix, vertices, start, end, layers.get(i),
                                scale * window.pulse, seed + (i == 2 ? 63 : i * 31L), window);
                    }
                });
    }

    record DecalWindow(float size, float alpha) {}

    static DecalWindow decalWindow(float radius, int lifetime, float age, float growthStart, boolean quadraticFade) {
        if (lifetime < 1 || age >= lifetime) return null;
        float size = Math.max(0.5f, radius) * (growthStart + (1 - growthStart) * clamp(age / 5));
        float progress = clamp(age / lifetime);
        float alpha = quadraticFade ? 1 - progress * progress : clamp((1 - progress) / (1 - 0.82f));
        return new DecalWindow(size, alpha);
    }

    /** Ground-fixed decal with five-tick growth and final fade. */
    private static RigFrame decalFrame(ItemDisplay display, float delta, CompoundTag decal) {
        float radius = decal.getFloatOr("radius", 0), yaw = decal.getFloatOr("yaw", 0);
        float yOffset = decal.getFloatOr("y_offset", 0.005f);
        int lifetime = decal.getIntOr("lifetime", 0);
        float age = display.tickCount + delta;
        Identifier texture = Identifier.tryParse(decal.getStringOr("texture", ""));
        if (texture == null || !texture.getPath().startsWith("textures/") ||
                !Float.isFinite(radius) || radius <= 0 || radius > 100 || !Float.isFinite(yaw) ||
                !Float.isFinite(yOffset) || Math.abs(yOffset) > 0.1f || lifetime > 72000) return HIDDEN;
        float growthStart = decal.getFloatOr("growth_start", 0.72f);
        if (!Float.isFinite(growthStart) || growthStart < 0 || growthStart > 1) return HIDDEN;
        DecalWindow window = decalWindow(radius, lifetime, age, growthStart,
                decal.getBooleanOr("quadratic_fade", false));
        if (window == null) return HIDDEN;
        float size = window.size();
        float alpha = window.alpha();
        double angle = Math.toRadians(-yaw);
        Vec3 right = new Vec3(Math.cos(angle), 0, Math.sin(angle)).scale(size);
        Vec3 forward = new Vec3(-Math.sin(angle), 0, Math.cos(angle)).scale(size);
        TextureLayer layer = new TextureLayer(texture, size, alpha, 1, 1, 1, 1, false, 0, 0, 0);
        return (pose, collector, camera) -> collector.submitCustomGeometry(pose,
                RenderTypes.entityTranslucentEmissive(texture), (matrix, vertices) -> {
                    Vec3 center = new Vec3(0, yOffset, 0);
                    texturedVertex(matrix, vertices, center.subtract(right).subtract(forward), 1, 1, layer);
                    texturedVertex(matrix, vertices, center.subtract(right).add(forward), 1, 0, layer);
                    texturedVertex(matrix, vertices, center.add(right).add(forward), 0, 0, layer);
                    texturedVertex(matrix, vertices, center.add(right).subtract(forward), 0, 1, layer);
                });
    }

    /** Animated ground and camera-facing impact sprites. */
    private static RigFrame impactFrame(ItemDisplay display, float delta, CompoundTag data) {
        int sprites = data.getIntOr("frames", 0);
        int steps = data.getIntOr("animation_steps", sprites);
        float ticks = data.getFloatOr("ticks_per_frame", 0), size = data.getFloatOr("size", 0);
        if (steps < 1 || steps > 64 || !Float.isFinite(ticks) || ticks < 0.25f || ticks > 8 ||
                !Float.isFinite(size) || size <= 0 || size > 100) return HIDDEN;
        int lifetime = (int)Math.ceil(steps * ticks);
        int initialAge = data.getIntOr("initial_age", 0);
        if (initialAge < 0 || initialAge >= lifetime) return HIDDEN;
        float age = initialAge + display.tickCount + delta;
        if (age >= lifetime) return HIDDEN;
        String prefix = data.getStringOr("texture", "");
        if (prefix.isEmpty() || prefix.length() > 256) return HIDDEN;
        boolean linearGrowth = data.getIntOr("linear_growth", 0) != 0;
        boolean quadraticFade = data.getIntOr("quadratic_fade", 0) != 0;
        float startRadius = data.getFloatOr("start_radius", -1);
        if (!Float.isFinite(startRadius) || (startRadius != -1 && (startRadius < 0 || startRadius > 100))) return HIDDEN;
        boolean fixedBillboard = data.getIntOr("fixed_billboard", 0) != 0;
        int step = linearGrowth || quadraticFade ? (initialAge + display.tickCount) * steps / lifetime : (int)(age / ticks);
        int sprite = ImpactSprites.index(step, steps, sprites);
        if (sprite < 0) return HIDDEN;
        Identifier texture = Identifier.tryParse(prefix + sprite + ".png");
        if (texture == null || !texture.getPath().startsWith("textures/")) return HIDDEN;
        float progress = clamp(age / lifetime);
        float fade = clamp((progress - 0.6f) / 0.4f);
        float radius = startRadius >= 0 ? expandingRadius(startRadius, size, progress)
                : size * (fixedBillboard ? 1 : linearGrowth ? progress : 0.75f + 0.5f * progress);
        boolean flat = data.getIntOr("flat", 0) != 0, orange = data.getIntOr("orange", 0) != 0;
        float alpha = quadraticFade ? quadraticOpacity(progress)
                : fixedBillboard ? 1 : linearGrowth ? 0.8f * (1 - progress * progress) : 1 - fade * fade * (3 - 2 * fade);
        if ((linearGrowth || quadraticFade) && alpha <= 0.001f) return HIDDEN;
        TextureLayer layer = new TextureLayer(texture, radius, alpha,
                1, 1, orange ? 0.48f : 1, orange ? 0.08f : 1, false, 0, 0, 0);
        return (pose, collector, camera) -> {
            var r = new org.joml.Vector3f(1, 0, 0);
            var u = new org.joml.Vector3f(0, flat ? 0 : 1, flat ? 1 : 0);
            if (!flat) {
                r.rotate(camera.orientation);
                if (fixedBillboard) r.set(r.x(), 0, r.z()).normalize();
                else u.rotate(camera.orientation);
            }
            Vec3 right = new Vec3(r.x(), r.y(), r.z()).scale(radius);
            Vec3 up = new Vec3(u.x(), u.y(), u.z()).scale(radius);
            collector.submitCustomGeometry(pose, RenderTypes.entityTranslucentEmissive(texture), (matrix, vertices) -> {
                texturedVertex(matrix, vertices, right.scale(-1).subtract(up), fixedBillboard ? 1 : 0, flat ? 0 : 1, layer);
                texturedVertex(matrix, vertices, right.scale(-1).add(up), fixedBillboard ? 1 : 0, flat ? 1 : 0, layer);
                texturedVertex(matrix, vertices, right.add(up), fixedBillboard ? 0 : 1, flat ? 1 : 0, layer);
                texturedVertex(matrix, vertices, right.subtract(up), fixedBillboard ? 0 : 1, flat ? 0 : 1, layer);
            });
        };
    }

    static float expandingRadius(float start, float end, float progress) {
        return start + (end - start) * clamp(progress);
    }

    static float quadraticOpacity(float progress) {
        float t = clamp(progress);
        return 1 - t * t;
    }

    /** A water wake starts as one horizontal square, then separates into two foam patches. */
    private static RigFrame waterWakeFrame(ItemDisplay display, float delta, CompoundTag data) {
        float age = display.tickCount + delta;
        float scale = data.getFloatOr("scale", 0), yaw = data.getFloatOr("yaw", Float.NaN);
        String prefix = data.getStringOr("texture", "");
        if (age >= 12 || !Float.isFinite(scale) || scale < 0.35f || scale > 100 ||
                !Float.isFinite(yaw) || prefix.isEmpty() || prefix.length() > 256) return HIDDEN;
        int frame = Math.clamp((int)(age / 3), 0, 3);
        Identifier texture = Identifier.tryParse(prefix + frame + ".png");
        if (texture == null || !texture.getPath().startsWith("textures/")) return HIDDEN;
        float size = scale * (0.65f + clamp(age / 5) * 0.35f);
        float opacity = 0.75f * quadraticOpacity(age / 12);
        if (opacity <= 0.001f) return HIDDEN;
        double angle = Math.toRadians(yaw);
        Vec3 right = new Vec3(Math.cos(angle), 0, Math.sin(angle));
        Vec3 forward = new Vec3(-Math.sin(angle), 0, Math.cos(angle));
        float radius = size * (frame == 0 ? 0.85f : 0.78f + frame * 0.08f);
        float spread = size * (0.35f + frame * 0.38f);
        TextureLayer layer = new TextureLayer(texture, radius, opacity, 1, 1, 1, 1, false, 0, 0, 0);
        return (pose, collector, camera) -> collector.submitCustomGeometry(pose,
                RenderTypes.entityTranslucentEmissive(texture), (matrix, vertices) -> {
                    if (frame == 0) {
                        waterWakeQuad(matrix, vertices, new Vec3(0, 0.035, 0), right, forward, radius, layer);
                    } else {
                        Vec3 center = new Vec3(0, 0.035, 0);
                        waterWakeQuad(matrix, vertices, center.subtract(right.scale(spread)), right, forward, radius, layer);
                        waterWakeQuad(matrix, vertices, center.add(right.scale(spread)), right, forward, radius, layer);
                    }
                });
    }

    private static void waterWakeQuad(PoseStack.Pose pose, VertexConsumer vertices, Vec3 center,
                                      Vec3 right, Vec3 forward, float radius, TextureLayer layer) {
        Vec3 r = right.scale(radius), f = forward.scale(radius);
        texturedVertex(pose, vertices, center.subtract(r).subtract(f), 0, 0, layer);
        texturedVertex(pose, vertices, center.subtract(r).add(f), 0, 1, layer);
        texturedVertex(pose, vertices, center.add(r).add(f), 1, 1, layer);
        texturedVertex(pose, vertices, center.add(r).subtract(f), 1, 0, layer);
    }

    /** A double-sided oriented ring, with the released SonicRingParticle size and alpha curves. */
    private static RigFrame ringFrame(ItemDisplay display, float delta, CompoundTag ring) {
        String path = ring.getStringOr("texture", "");
        Identifier texture = Identifier.tryParse(path);
        float yaw = ring.getFloatOr("yaw", Float.NaN), pitch = ring.getFloatOr("pitch", Float.NaN);
        float scale = ring.getFloatOr("scale", 0);
        int lifetime = ring.getIntOr("lifetime", 0);
        if (texture == null || !texture.getPath().startsWith("textures/") || path.length() > 256
                || !Float.isFinite(yaw) || !Float.isFinite(pitch) || !Float.isFinite(scale)
                || scale <= 0 || scale > 32 || lifetime < 1 || lifetime > 200) return HIDDEN;
        float progress = Math.clamp((display.tickCount + delta) / lifetime, 0, 1);
        float size = scale * Math.max(0, 1 - progress - (float)Math.pow(2000, -progress));
        float alpha = 0.95f * (1 - progress * progress * (3 - 2 * progress));
        if (size <= 0 || alpha <= 0) return HIDDEN;
        var rotation = new org.joml.Quaternionf().rotationY(yaw).rotateX(pitch);
        var points = new org.joml.Vector3f[] {
                new org.joml.Vector3f(-1, -1, 0), new org.joml.Vector3f(-1, 1, 0),
                new org.joml.Vector3f(1, 1, 0), new org.joml.Vector3f(1, -1, 0)
        };
        for (var point : points) rotation.transform(point).mul(size);
        float[] u = {1, 1, 0, 0}, v = {1, 0, 0, 1};
        return (pose, collector, camera) -> collector.submitCustomGeometry(pose,
                RenderTypes.entityTranslucentEmissive(texture), (matrix, vertices) -> {
                    for (int i = 0; i < 8; i++) {
                        int index = i < 4 ? i : 7 - i;
                        var p = points[index];
                        vertices.addVertex(matrix, p.x(), p.y(), p.z())
                                .setColor(1f, 1f, 1f, alpha).setUv(u[index], v[index])
                                .setOverlay(OverlayTexture.NO_OVERLAY).setLight(0xF000F0)
                                .setNormal(matrix, 0, 0, i < 4 ? 1 : -1);
                    }
                });
    }

    /** Bounded, pack-defined animated texture layers along a segment. */
    private static RigFrame textureFrame(ItemDisplay display, float delta, CompoundTag ribbon) {
        Vec3 segment = new Vec3(ribbon.getFloatOr("x", 0), ribbon.getFloatOr("y", 0), ribbon.getFloatOr("z", 0));
        double length = segment.length();
        int lifetime = ribbon.getIntOr("lifetime", 0);
        float age = display.tickCount + delta;
        if (!Double.isFinite(length) || length < 0.001 || length > 256 || lifetime < 1
                || lifetime > 200 || age >= lifetime) return HIDDEN;
        ListTag rows = ribbon.getListOrEmpty("layers");
        if (rows.isEmpty() || rows.size() > 5) return HIDDEN;
        var layers = new ArrayList<TextureLayer>(rows.size());
        for (int i = 0; i < rows.size(); i++) {
            var row = rows.getCompoundOrEmpty(i);
            int frames = row.getIntOr("frames", 0);
            int repeats = row.getIntOr("repeats", 0);
            float width = row.getFloatOr("width", 0), alpha = row.getFloatOr("alpha", 0);
            if (frames < 1 || frames > 64 || repeats < 1 || repeats > 64
                    || !Float.isFinite(width) || width <= 0 || width > 32
                    || !Float.isFinite(alpha) || alpha <= 0 || alpha > 1) return HIDDEN;
            String prefix = row.getStringOr("texture", "");
            if (prefix.isEmpty() || prefix.length() > 256) return HIDDEN;
            int frame = textureIndex(age, lifetime, frames);
            Identifier texture = Identifier.tryParse(prefix + (frames > 1 ? Integer.toString(frame) : "") + ".png");
            if (texture == null || !texture.getPath().startsWith("textures/")) return HIDDEN;
            float r = row.getFloatOr("r", 1), g = row.getFloatOr("g", 1), b = row.getFloatOr("b", 1);
            if (!Float.isFinite(r) || !Float.isFinite(g) || !Float.isFinite(b)
                    || r < 0 || r > 1 || g < 0 || g > 1 || b < 0 || b > 1) return HIDDEN;
            float scroll = row.getFloatOr("scroll", 0), fade = row.getFloatOr("edge_fade", 0),
                    overlap = row.getFloatOr("overlap", 0);
            if (!Float.isFinite(scroll) || scroll < 0 || scroll > 1
                    || !Float.isFinite(fade) || fade < 0 || fade > 0.5f
                    || !Float.isFinite(overlap) || overlap < 0 || overlap >= 0.5f
                    || (scroll > 0 && (fade <= 0 || overlap <= 0))) return HIDDEN;
            layers.add(new TextureLayer(texture, width, alpha, repeats, r, g, b, frames == 1, scroll, fade, overlap));
        }
        boolean flat = ribbon.getIntOr("flat", 0) != 0;
        Vec3 start = segment.scale(-0.5), end = segment.scale(0.5);
        Vec3 midpoint = display.position();
        double beamClock = (double)display.level().getGameTime() + delta;
        var player = Minecraft.getInstance().player;
        var vehicle = player == null ? null : player.getVehicle();
        boolean controlling = vehicle != null && vehicle.getId() == ribbon.getIntOr("source", -1)
                && vehicle.getFirstPassenger() == player;
        var source = display.level().getEntity(ribbon.getIntOr("source", -1));
        return (pose, collector, camera) -> {
            // Preserve the authoritative impact point; only replace the visual origin.
            Vec3 locator = RigLocators.position(source, "beamBone", delta);
            Vec3 origin = beamOrigin(start, midpoint, locator);
            if (origin.distanceToSqr(end) <= 0.000001) return;
            Vec3 direction = end.subtract(origin).normalize();
            Vec3 a = direction.cross(Math.abs(direction.y) > 0.85 ? new Vec3(1, 0, 0) : new Vec3(0, 1, 0)).normalize();
            Vec3 b = direction.cross(a).normalize();
            Vec3 view = camera.pos.subtract(midpoint);
            var cameraRight = new org.joml.Vector3f(1, 0, 0).rotate(camera.orientation);
            Vec3 right = new Vec3(cameraRight.x(), cameraRight.y(), cameraRight.z());
            Vec3 fallback = right.subtract(direction.scale(right.dot(direction))).normalize();
            if (fallback.lengthSqr() < 1e-6) fallback = a;
            boolean firstPerson = controlling && camera.isFirstPerson;
            Vec3 radial = direction.cross(view.normalize());
            Vec3 facing = radial.normalize();
            if (facing.dot(fallback) < 0) facing = facing.scale(-1);
            float blend = firstPerson ? 0 : Math.clamp((float)((radial.length() - 0.05) / 0.15), 0, 1);
            final Vec3 primary = fallback.lerp(facing, blend * blend * (3 - 2 * blend)).normalize();
            final Vec3 secondary = direction.cross(primary).normalize();
            Vec3 beamStart = firstPerson ? origin.add(direction.scale(Math.min(1, Math.max(0, origin.distanceTo(end) - 0.05)))) : origin;
            for (TextureLayer layer : layers) {
                collector.submitCustomGeometry(pose, RenderTypes.entityTranslucentEmissive(layer.texture),
                        (matrix, vertices) -> {
                            if (layer.scroll > 0) {
                                scrollingRibbon(matrix, vertices, beamStart, end, primary, secondary, layer, beamClock, firstPerson);
                                return;
                            }
                            for (int i = 0; i < layer.repeats; i++) {
                                Vec3 p = beamStart.lerp(end, (double) i / layer.repeats);
                                Vec3 q = beamStart.lerp(end, (double) (i + 1) / layer.repeats);
                                texturedQuad(matrix, vertices, p, q, a.scale(layer.width), layer);
                                if (!flat) texturedQuad(matrix, vertices, p, q, b.scale(layer.width), layer);
                            }
                        });
            }
            if (source != null && layers.getFirst().texture().getPath().equals("textures/particle/raevyx/beam/lightning_beam.png")) {
                var cameraUp = new org.joml.Vector3f(0, 1, 0).rotate(camera.orientation);
                var uuid = source.getUUID();
                BeamDetails.render(pose, collector, beamStart, end, primary, secondary, right,
                        new Vec3(cameraUp.x(), cameraUp.y(), cameraUp.z()), source.tickCount + delta,
                        uuid.getMostSignificantBits() ^ uuid.getLeastSignificantBits(),
                        layers.getFirst().g(), layers.getFirst().b(), firstPerson);
            }
        };
    }

    /** The release uses the interpolated animated mouth whenever it exists. */
    static Vec3 beamOrigin(Vec3 fallback, Vec3 midpoint, Vec3 locator) {
        return locator == null ? fallback : locator.subtract(midpoint);
    }

    record TextureLayer(Identifier texture, float width, float alpha, int repeats,
                        float r, float g, float b, boolean longitudinalU,
                        float scroll, float fade, float overlap) {}

    /** BeamRibbonRenderer: overlapping scrolling tiles with smooth end and seam fades. */
    private static void scrollingRibbon(PoseStack.Pose pose, VertexConsumer out, Vec3 start, Vec3 end,
                                        Vec3 right, Vec3 companion, TextureLayer layer, double clock, boolean firstPerson) {
        float span = 1f / layer.repeats, step = span * (1 - layer.overlap);
        double phase = clock * layer.scroll;
        float scroll = (float)(phase - Math.floor(phase)) * step;
        int segments = Math.clamp((int)Math.ceil(start.distanceTo(end) * 0.75), 12, 48);
        for (int tile = -2; tile <= (int)Math.ceil(1 / step) + 1; tile++) {
            float tileStart = tile * step + scroll;
            float lo = Math.max(0, tileStart), hi = Math.min(1, tileStart + span);
            if (hi - lo <= 1e-6f) continue;
            int count = Math.max(4, (int)Math.ceil((hi - lo) * segments));
            for (int i = 0; i < count; i++) {
                float p = lo + (hi - lo) * i / count, q = lo + (hi - lo) * (i + 1) / count;
                float u = (p - tileStart) / span, v = (q - tileStart) / span;
                float pa = layer.alpha * edgeFade(p, layer.fade) * edgeFade(u, layer.overlap);
                float qa = layer.alpha * edgeFade(q, layer.fade) * edgeFade(v, layer.overlap);
                Vec3 p0 = start.lerp(end, p), p1 = start.lerp(end, q);
                beamQuad(pose, out, p0, p1, right.scale(layer.width * (firstPerson ? 1 : 1.5)), u, v, pa, qa, layer);
                if (!firstPerson) beamQuad(pose, out, p0, p1, companion.scale(layer.width * 1.5), u, v, pa, qa, layer);
            }
        }
    }

    static float edgeFade(float progress, float fraction) {
        float a = Math.clamp(progress / fraction, 0, 1), b = Math.clamp((1 - progress) / fraction, 0, 1);
        return a * a * (3 - 2 * a) * b * b * (3 - 2 * b);
    }

    private static void beamQuad(PoseStack.Pose pose, VertexConsumer out, Vec3 p, Vec3 q, Vec3 axis,
                                 float u, float v, float pa, float qa, TextureLayer layer) {
        beamVertex(pose, out, p.subtract(axis), u, 1, pa, layer);
        beamVertex(pose, out, q.subtract(axis), v, 1, qa, layer);
        beamVertex(pose, out, q.add(axis), v, 0, qa, layer);
        beamVertex(pose, out, p.add(axis), u, 0, pa, layer);
    }

    private static void beamVertex(PoseStack.Pose pose, VertexConsumer out, Vec3 p,
                                   float u, float v, float alpha, TextureLayer layer) {
        out.addVertex(pose, (float)p.x, (float)p.y, (float)p.z)
                .setColor(layer.r, layer.g, layer.b, alpha).setUv(u, v)
                .setOverlay(OverlayTexture.NO_OVERLAY).setLight(0xF000F0).setNormal(pose, 0, 1, 0);
    }

    static int textureIndex(float age, int lifetime, int frames) {
        return Math.clamp((int) (age * frames / lifetime), 0, frames - 1);
    }

    private static void texturedQuad(PoseStack.Pose pose, VertexConsumer out, Vec3 start, Vec3 end, Vec3 axis, TextureLayer layer) {
        texturedVertex(pose, out, start.add(axis), 0, 0, layer);
        texturedVertex(pose, out, end.add(axis), 0, 1, layer);
        texturedVertex(pose, out, end.subtract(axis), 1, 1, layer);
        texturedVertex(pose, out, start.subtract(axis), 1, 0, layer);
    }

    private static void texturedVertex(PoseStack.Pose pose, VertexConsumer out, Vec3 p, float u, float v, TextureLayer layer) {
        out.addVertex(pose, (float) p.x, (float) p.y, (float) p.z)
                .setColor(layer.r, layer.g, layer.b, layer.alpha)
                .setUv(layer.longitudinalU ? v : u, layer.longitudinalU ? u : v).setOverlay(OverlayTexture.NO_OVERLAY)
                .setLight(0xF000F0).setNormal(pose, 0, 1, 0);
    }

    private static List<Layer> readLayers(CompoundTag tag) {
        ListTag list = tag.getListOrEmpty("layers");
        if (list.isEmpty() || list.size() > 4) return List.of();
        var layers = new ArrayList<Layer>(list.size());
        for (int i = 0; i < list.size(); i++) {
            ListTag row = list.getListOrEmpty(i);
            if (row.size() != 7) return List.of();
            float[] values = new float[7];
            for (int j = 0; j < 7; j++) {
                values[j] = row.getFloatOr(j, Float.NaN);
                if (!Float.isFinite(values[j]) || values[j] < 0 || values[j] > 1) return List.of();
            }
            layers.add(new Layer(values[0], values[1], values[2], values[3], values[4], values[5], values[6]));
        }
        return List.copyOf(layers);
    }

    private static float clamp(float value) { return Math.clamp(value, 0, 1); }

    static Window window(float age, int lifetime, boolean grow) {
        if (!grow) {
            float fade = Math.min(1.5f, Math.max(0.75f, lifetime * 0.4f));
            return new Window(0, 1, 1, clamp((lifetime - age) / fade));
        }
        float growTicks = Math.max(2, lifetime * 0.34f);
        float retractStart = growTicks + 0.75f;
        float retractTicks = Math.max(1.5f, Math.min(2.75f, lifetime - retractStart));
        float inverse = 1 - clamp(age / growTicks);
        float t = clamp((age - retractStart) / retractTicks);
        return new Window(t * t * (3 - 2 * t), 1 - inverse * inverse * inverse,
                age >= growTicks && age < retractStart ? 1.32f : 1, 1);
    }

    private static void renderLayer(PoseStack.Pose pose, VertexConsumer consumer, Vec3 start, Vec3 end,
                                    Layer layer, float scale, long seed, Window window) {
        Vec3 direction = end.subtract(start).normalize();
        Vec3 axisA = direction.cross(Math.abs(direction.y) > 0.85 ? new Vec3(1, 0, 0) : new Vec3(0, 1, 0)).normalize();
        Vec3 axisB = direction.cross(axisA).normalize();
        Vec3 diagA = axisA.add(axisB).normalize(), diagB = axisA.subtract(axisB).normalize();
        scale *= layer.scale;
        float width = (0.02f + scale * layer.width) * 1.4f;
        float jitter = 0.006f + scale * layer.jitter;
        float alpha = window.alpha * layer.alpha;
        Vec3[] points = new Vec3[8];
        var random = RandomSource.create(seed);
        float a = 0, b = 0;
        for (int i = 7; i >= 0; i--) {
            points[i] = start.lerp(end, i / 7f).add(axisA.scale(a * jitter)).add(axisB.scale(b * jitter));
            a += random.nextInt(11) - 5;
            b += random.nextInt(11) - 5;
        }
        for (int i = 0; i < 7; i++) {
            float t0 = i / 7f, t1 = (i + 1) / 7f;
            float lo = Math.max(t0, window.start), hi = Math.min(t1, window.end);
            if (hi <= lo) continue;
            Vec3 p0 = points[i].lerp(points[i + 1], (lo - t0) / (t1 - t0));
            Vec3 p1 = points[i].lerp(points[i + 1], (hi - t0) / (t1 - t0));
            float w0 = width * (1.08f - lo * 0.22f), w1 = width * (1.08f - hi * 0.22f);
            ribbon(pose, consumer, p0, p1, axisA, w0, w1, layer, alpha);
            ribbon(pose, consumer, p0, p1, axisB, w0, w1, layer, alpha);
            ribbon(pose, consumer, p0, p1, diagA, w0 * 0.82f, w1 * 0.82f, layer, alpha * 0.92f);
            ribbon(pose, consumer, p0, p1, diagB, w0 * 0.82f, w1 * 0.82f, layer, alpha * 0.92f);
        }
    }

    private static void ribbon(PoseStack.Pose pose, VertexConsumer out, Vec3 start, Vec3 end, Vec3 axis,
                               float w0, float w1, Layer layer, float alpha) {
        Vec3 a = axis.scale(w0), b = axis.scale(w1);
        vertex(pose, out, start.add(a), layer, alpha);
        vertex(pose, out, end.add(b), layer, alpha);
        vertex(pose, out, end.subtract(b), layer, alpha);
        vertex(pose, out, start.subtract(a), layer, alpha);
    }

    private static void vertex(PoseStack.Pose pose, VertexConsumer out, Vec3 pos, Layer layer, float alpha) {
        out.addVertex(pose, (float) pos.x, (float) pos.y, (float) pos.z).setColor(layer.r, layer.g, layer.b, alpha);
    }
}
