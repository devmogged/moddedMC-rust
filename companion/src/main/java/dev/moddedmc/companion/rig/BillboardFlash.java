package dev.moddedmc.companion.rig;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.serialization.Codec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.resources.Identifier;
import net.minecraft.util.RandomSource;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Vector3f;

/** A seeded, repeating camera-facing flash on a rig's world-space origin. */
final class BillboardFlash {
    private static final long CYCLE_SEED = 0xD1B54A32D192ED03L;
    private BillboardFlash() {}

    record Style(String texture, float halfSize, float lifetime, float delay,
                 float alpha, float turns, float red, float green, float blue) {
        static final Codec<Style> CODEC = RecordCodecBuilder.create(instance -> instance.group(
                Codec.STRING.fieldOf("texture").forGetter(Style::texture),
                Codec.floatRange(.001f, 100).fieldOf("half_size").forGetter(Style::halfSize),
                Codec.floatRange(.5f, 1200).fieldOf("lifetime").forGetter(Style::lifetime),
                Codec.floatRange(0, 1200).fieldOf("delay").forGetter(Style::delay),
                Codec.floatRange(0, 1).fieldOf("alpha").forGetter(Style::alpha),
                Codec.floatRange(0, 16).fieldOf("turns").forGetter(Style::turns),
                Codec.floatRange(0, 1).fieldOf("red").forGetter(Style::red),
                Codec.floatRange(0, 1).fieldOf("green").forGetter(Style::green),
                Codec.floatRange(0, 1).fieldOf("blue").forGetter(Style::blue)
        ).apply(instance, Style::new));
    }

    record Sample(float halfSize, float alpha, float angle) {}

    static Sample sample(Style style, float age, long seed) {
        float period = style.lifetime + style.delay;
        float clock = Math.max(0, age) + RandomSource.create(seed).nextFloat() * period;
        long cycle = (long)Math.floor(clock / period);
        float time = clock - cycle * period;
        if (time >= style.lifetime) return null;
        float life = time / style.lifetime;
        float size = style.halfSize * (1 - smooth(life));
        float alpha = style.alpha * smooth(life / .12f) * smooth(1 - life);
        if (size <= .001f || alpha <= .01f) return null;
        var random = RandomSource.create(seed ^ CYCLE_SEED * (cycle + 1));
        float angle = random.nextFloat() * (float)(Math.PI * 2);
        angle += (random.nextBoolean() ? 1 : -1) * style.turns * (float)(Math.PI * 2) * life;
        return new Sample(size, alpha, angle);
    }

    private static float smooth(float t) {
        t = Math.clamp(t, 0, 1);
        return t*t*(3-2*t);
    }

    static void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera,
                       Identifier texture, Style style, Sample sample) {
        if (texture == null || sample == null) return;
        // Undo the display's rotation and scale for the billboard axes: the source
        // renders the flash in world units, outside the scaled projectile model.
        var inverse = new Matrix4f(pose.last().pose()).invert();
        var r = inverse.transformDirection(new Vector3f(1, 0, 0).rotate(camera.orientation));
        var u = inverse.transformDirection(new Vector3f(0, 1, 0).rotate(camera.orientation));
        if (!r.isFinite() || !u.isFinite()) return;
        Vec3 right = new Vec3(r.x(), r.y(), r.z());
        Vec3 up = new Vec3(u.x(), u.y(), u.z());
        double sin = Math.sin(sample.angle), cos = Math.cos(sample.angle);
        Vec3 x = right.scale(cos * sample.halfSize).add(up.scale(sin * sample.halfSize));
        Vec3 y = up.scale(cos * sample.halfSize).subtract(right.scale(sin * sample.halfSize));
        collector.submitCustomGeometry(pose, RenderTypes.entityTranslucentEmissive(texture), (matrix, out) ->
                BeamDetails.rectangle(matrix, out, Vec3.ZERO, x, y, style.red, style.green, style.blue, sample.alpha));
    }
}
