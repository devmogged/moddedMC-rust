package dev.moddedmc.companion;

import com.mojang.blaze3d.vertex.VertexConsumer;

/** A bounded material displacement evaluated after the model's pose transforms. */
public record MobVertexWave(float[] amplitude, float[] phase, float speed, boolean absoluteY) {
    public float x(float x, float time) {
        return x + amplitude[0] * (float) Math.sin(x + time * speed + phase[0]);
    }

    public float y(float y, float time) {
        float wave = (float) Math.sin(y + time * speed + phase[1]);
        return y + amplitude[1] * (absoluteY ? Math.abs(wave) : wave);
    }

    public float z(float z, float time) {
        return z + amplitude[2] * (float) Math.sin(z + time * speed + phase[2]);
    }

    VertexConsumer wrap(VertexConsumer target, float time) {
        return new Vertices(target, this, time);
    }

    private record Vertices(VertexConsumer target, MobVertexWave wave, float time) implements VertexConsumer {
        @Override public VertexConsumer addVertex(float x, float y, float z) {
            target.addVertex(wave.x(x, time), wave.y(y, time), wave.z(z, time));
            return this;
        }
        @Override public void addVertex(float x, float y, float z, int color, float u, float v,
                                        int overlay, int light, float nx, float ny, float nz) {
            target.addVertex(wave.x(x, time), wave.y(y, time), wave.z(z, time),
                    color, u, v, overlay, light, nx, ny, nz);
        }
        @Override public VertexConsumer setColor(int r, int g, int b, int a) { target.setColor(r, g, b, a); return this; }
        @Override public VertexConsumer setColor(int color) { target.setColor(color); return this; }
        @Override public VertexConsumer setUv(float u, float v) { target.setUv(u, v); return this; }
        @Override public VertexConsumer setUv1(int u, int v) { target.setUv1(u, v); return this; }
        @Override public VertexConsumer setUv2(int u, int v) { target.setUv2(u, v); return this; }
        @Override public VertexConsumer setUv3(float u, float v) { target.setUv3(u, v); return this; }
        @Override public VertexConsumer setNormal(float x, float y, float z) { target.setNormal(x, y, z); return this; }
        @Override public VertexConsumer setLineWidth(float width) { target.setLineWidth(width); return this; }
    }
}
