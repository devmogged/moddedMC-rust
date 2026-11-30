package dev.moddedmc.companion.rig;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.resources.Identifier;
import net.minecraft.util.RandomSource;
import net.minecraft.world.phys.Vec3;

/** Release 0.9.88's seeded lightning strands and star/zap emitters in world-space. */
final class BeamDetails {
    private static final long SLOT = 0x9E3779B97F4A7C15L, CYCLE = 0xD1B54A32D192ED03L;
    private static final long BOLT = 0x94D049BB133111EBL;
    private static final String PARTICLE = "textures/particle/shared/";
    private BeamDetails() {}

    static void render(PoseStack pose, SubmitNodeCollector collector, Vec3 start, Vec3 end,
                       Vec3 right, Vec3 second, Vec3 cameraRight, Vec3 cameraUp,
                       float age, long seed, float g, float b, boolean firstPerson) {
        Vec3 forward = end.subtract(start).normalize();
        float length = (float)start.distanceTo(end);
        if (length <= .05f) return;
        collector.submitCustomGeometry(pose, RenderTypes.lightning(), (matrix, vertices) -> {
            for (int strand = 0; strand < 2; strand++) {
                float clock = age + strand * 2;
                int generation = (int)Math.floor(clock / 4);
                float t = clock - generation * 4;
                float flash = Math.min(1, t/.25f) * (1-Math.clamp((t-.75f)/3.25f,0,1));
                if (flash <= .01f) continue;
                long boltSeed = seed ^ BOLT * (strand + 1) ^ SLOT * generation;
                int segments = Math.clamp((int)Math.ceil(length/2),6,40);
                float radius = Math.min(1.2f,length*.11f), width = .35f+flash*.65f;
                Vec3 previous = start;
                for (int i = 1; i <= segments; i++) {
                    float p = (float)i/segments, envelope = Math.min(1,Math.min(p,1-p)*6);
                    Vec3 next = start.add(forward.scale(length*p))
                            .add(right.scale(noise(boltSeed+i*2L)*radius*envelope))
                            .add(second.scale(noise(boltSeed+i*2L+1)*radius*envelope));
                    for (Vec3 axis : new Vec3[]{right,second}) {
                        cross(matrix, vertices, previous, next, axis.scale(.10f*width), 1,g,b,flash*.35f);
                        cross(matrix, vertices, previous, next, axis.scale(.035f*width), 1,.8f+g*.2f,.8f+b*.2f,flash);
                    }
                    previous = next;
                }
            }
        });
        flashes(pose, collector, start, forward, right, second, cameraRight, cameraUp,
                length, age, seed ^ 0x6A09E667F3BCC909L, g, b, firstPerson, false);
        flashes(pose, collector, start, forward, right, second, cameraRight, cameraUp,
                length, age, seed ^ 0xBB67AE8584CAA73BL, g, b, firstPerson, true);
    }

    private static void flashes(PoseStack pose, SubmitNodeCollector collector, Vec3 start,
            Vec3 forward, Vec3 right, Vec3 second, Vec3 cameraRight, Vec3 cameraUp,
            float length, float age, long seed, float g, float b, boolean firstPerson, boolean zap) {
        float renderLength = length*.95f;
        for (int slot = 0; slot < (zap ? 8 : 16); slot++) {
            long slotSeed = seed ^ SLOT*(slot+1L);
            var rng = RandomSource.create(slotSeed);
            float lifetime = mix(rng.nextFloat(),4,zap ? 6 : 8);
            if (zap) lifetime = 8; // sixteen frames, half a tick each
            float delay = mix(rng.nextFloat(),zap ? 2 : 1,zap ? 6 : 4);
            float period = lifetime+delay, clock = age+rng.nextFloat()*period;
            long cycle = (long)Math.floor(clock/period);
            float t = clock-cycle*period;
            if (t >= lifetime) continue;
            float life = t/lifetime;
            var c = RandomSource.create(slotSeed ^ CYCLE*(cycle+1));
            float size = (zap ? 1 : 1.25f)*mix(c.nextFloat(),zap ? .9f : .5f,zap ? 1.15f : .75f);
            float inset = Math.min(size,renderLength*.5f);
            float z = mix(c.nextFloat(),inset,renderLength-inset)+t*mix(c.nextFloat(),.3f,.6f);
            if (z >= renderLength) continue;
            double radial = c.nextFloat()*Math.PI*2;
            float offset = Math.max(0,(zap ? .15f : .8f)+(c.nextFloat()*2-1)*(zap ? .15f : .25f));
            Vec3 center = start.add(forward.scale(z)).add(right.scale(Math.cos(radial)*offset))
                    .add(second.scale(Math.sin(radial)*offset));
            double angle = c.nextFloat()*Math.PI*2;
            float turns = mix(c.nextFloat(),zap ? 0 : .15f,zap ? 0 : .45f);
            angle += (c.nextBoolean() ? -1 : 1)*turns*Math.PI*2*life;
            float alpha = (zap ? .85f : smooth(life/.12f)*smooth(1-life))
                    *smooth(z/Math.max(size*2,.01f))*smooth((renderLength-z)/Math.max(size*2,.01f));
            float halfSize = size*(zap ? 1 : 1-smooth(life));
            if (alpha <= .01f || halfSize <= .001f) continue;
            Identifier texture = Identifier.fromNamespaceAndPath("saintsdragons", PARTICLE +
                    (zap ? "lightning/lightning_zap/lightning_zap"+Math.min(15,(int)(t/.5f))+".png" : "stars/star.png"));
            double rotation = angle;
            collector.submitCustomGeometry(pose, RenderTypes.entityTranslucentEmissive(texture), (matrix, out) -> {
                quad(matrix,out,center,zap ? right : cameraRight,zap ? forward : cameraUp,rotation,halfSize,g,b,alpha);
                if (zap && !firstPerson) quad(matrix,out,center,second,forward,rotation,halfSize,g,b,alpha);
            });
        }
    }

    private static float mix(float t,float a,float b) { return a+(b-a)*t; }
    private static float smooth(float t) { t=Math.clamp(t,0,1); return t*t*(3-2*t); }
    private static float noise(long seed) {
        long value=(seed^(seed>>>30))*0xBF58476D1CE4E5B9L;
        value=(value^(value>>>27))*BOLT;
        return ((value^(value>>>31))>>>40)/8388607.5f-1;
    }
    private static void cross(PoseStack.Pose m, VertexConsumer out, Vec3 p,Vec3 q,Vec3 a,float r,float g,float b,float alpha) {
        for (int sign : new int[]{1,-1}) {
            Vec3 v=a.scale(sign);
            for (Vec3 point : new Vec3[]{p.subtract(v),q.subtract(v),q.add(v),p.add(v)})
                out.addVertex(m,(float)point.x,(float)point.y,(float)point.z).setColor(r,g,b,alpha);
        }
    }
    private static void quad(PoseStack.Pose m,VertexConsumer out,Vec3 center,Vec3 right,Vec3 up,double angle,float size,float g,float b,float alpha) {
        Vec3 x=right.scale(Math.cos(angle)*size).add(up.scale(Math.sin(angle)*size));
        Vec3 y=up.scale(Math.cos(angle)*size).subtract(right.scale(Math.sin(angle)*size));
        Vec3[] points={center.subtract(x).subtract(y),center.subtract(x).add(y),center.add(x).add(y),center.add(x).subtract(y)};
        Vec3 n=up.cross(right).normalize();
        for(int side=0;side<2;side++) for(int i=0;i<4;i++) {
            int j=side==0?i:3-i; Vec3 p=points[j];
            out.addVertex(m,(float)p.x,(float)p.y,(float)p.z).setColor(1,g,b,alpha)
                    .setUv(j>=2?1:0,j==0||j==3?1:0).setOverlay(OverlayTexture.NO_OVERLAY)
                    .setLight(0xF000F0).setNormal(m,(float)n.x,(float)n.y,(float)n.z);
        }
    }
}
