package dev.moddedmc.companion;

import net.minecraft.world.phys.Vec3;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/** The release's two cart endpoints and the five rigid/nonuniform partial poses. */
final class MinecartCouplingGeometry {
    private static final float END_OFFSET = 13 / 16f;

    private MinecartCouplingGeometry() {}

    record Sample(int id, Vec3 position, Vec3 interpolated, float yaw, float pitch, float roll,
            Vec3 railCenter, Vec3 railFront, Vec3 railBack) {}
    record Endpoint(Vec3 base, float yaw, float pitch, float roll, float offset, boolean flip) {
        Vec3 point() {
            return base.add(yRotate(zRotate(xRotate(new Vec3(offset, 0, 0), roll), pitch), yaw));
        }

        Quaternionf rotation() {
            return new Quaternionf().rotationY(rad(yaw)).rotateZ(rad(pitch)).rotateX(rad(roll))
                    .rotateY(flip ? (float) Math.PI : 0);
        }
    }
    record Part(Vec3 position, Quaternionf rotation, Vector3f scale) {}

    private static float rad(float degrees) {
        return (float) Math.toRadians(degrees);
    }

    private static Vec3 xRotate(Vec3 p, double degrees) {
        double a = Math.toRadians(degrees), c = Math.cos(a), s = Math.sin(a);
        return new Vec3(p.x, p.y * c - p.z * s, p.y * s + p.z * c);
    }

    private static Vec3 yRotate(Vec3 p, double degrees) {
        double a = Math.toRadians(degrees), c = Math.cos(a), s = Math.sin(a);
        return new Vec3(p.x * c + p.z * s, p.y, p.z * c - p.x * s);
    }

    private static Vec3 zRotate(Vec3 p, double degrees) {
        double a = Math.toRadians(degrees), c = Math.cos(a), s = Math.sin(a);
        return new Vec3(p.x * c - p.y * s, p.x * s + p.y * c, p.z);
    }

    static Endpoint endpoint(Sample cart, Vec3 center) {
        long i = cart.id() * 493286711L;
        i = i * i * 4392167121L + i * 98761L;
        double x = (((float) (i >> 16 & 7L) + 0.5F) / 8.0F - 0.5F) * 0.004F;
        double y = (((float) (i >> 20 & 7L) + 0.5F) / 8.0F - 0.5F) * 0.004F + 0.375F;
        double z = (((float) (i >> 24 & 7L) + 0.5F) / 8.0F - 0.5F) * 0.004F;

        var position = cart.interpolated();
        float yaw = cart.yaw(), pitch = cart.pitch();
        var front = position.add(yRotate(new Vec3(0.5, 0, 0), 180 - yaw));
        var back = position.add(yRotate(new Vec3(-0.5, 0, 0), 180 - yaw));
        if (cart.railCenter() != null) {
            var rail = cart.railCenter();
            front = cart.railFront() == null ? rail : cart.railFront();
            back = cart.railBack() == null ? rail : cart.railBack();
            x += rail.x;
            y += (front.y + back.y) / 2;
            z += rail.z;
            var diff = back.subtract(front);
            if (diff.length() != 0.0) {
                diff = diff.normalize();
                yaw = (float) Math.toDegrees(Math.atan2(diff.z, diff.x));
                pitch = (float) (Math.atan(diff.y) * 73.0D);
            }
        } else {
            x += position.x;
            y += position.y;
            z += position.z;
        }
        boolean flip = front.distanceToSqr(center) > back.distanceToSqr(center);
        return new Endpoint(new Vec3(x, y + 2 / 16f, z), 180 - yaw, -pitch,
                cart.roll(), flip ? -END_OFFSET : END_OFFSET, flip);
    }

    static Part part(Sample first, Sample second, int part) {
        if (part < 0 || part > 4) return null;
        var center = first.position().add(second.position()).scale(0.5);
        var a = endpoint(first, center);
        var b = endpoint(second, center);
        var start = a.point();
        var end = b.point();
        var diff = end.subtract(start);
        double length = diff.length();
        if (!Double.isFinite(length) || length > 2048) return null;
        float yaw = (float) -Math.toDegrees(Math.atan2(diff.z, diff.x));
        float pitch = (float) Math.toDegrees(Math.atan2(diff.y, Math.hypot(diff.x, diff.z)));
        if (part == 4) {
            return new Part(start, new Quaternionf().rotationY(rad(yaw)).rotateZ(rad(pitch)),
                    new Vector3f((float) length, 1, 1));
        }
        var cart = part < 2 ? a : b;
        var rotation = cart.rotation();
        if ((part & 1) != 0) rotation.rotateY(rad(yaw - cart.yaw()));
        return new Part(cart.point(), rotation, new Vector3f(1, 1, 1));
    }
}
