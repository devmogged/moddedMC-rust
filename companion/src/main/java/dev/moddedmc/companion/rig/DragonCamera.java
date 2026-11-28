package dev.moddedmc.companion.rig;

import net.minecraft.client.Minecraft;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.Vec3;

/** Released rider camera distances and dive wobble, driven by the mounted rig. */
public final class DragonCamera {
    private record Profile(float ground, float air, float bank, float zoomRate,
                           float groundHeight, float airHeight, float airPitch) {}
    private static Profile profile(String species) {
        return switch (species) {
            case "raevyx" -> new Profile(15, 22, 5.5f, .075f, 1.55f, 8, 6);
            case "cindervane" -> new Profile(7, 25, 5.5f, .075f, 2.4f, 9, 10);
            case "ignivorus" -> new Profile(25, 30, 6.5f, .05f, 0, 10, 10);
            case "varasuchus" -> new Profile(10, 20, 0, .075f, 1, 6, 15);
            case "stegonaut" -> new Profile(8, 8, 0, .05f, 0, 0, 0);
            case "volitans" -> new Profile(12, 20, 5.5f, .05f, 0, 6, 10);
            case "nulljaw" -> new Profile(3, 8, 0, .05f, 0, 1, 0);
            case "atroxiia" -> new Profile(10, 10, 0, .05f, 1, 1, 0);
            default -> null;
        };
    }

    public record Frame(float zoom, float height, float lateral, float pitch,
                        float wobbleYaw, float wobblePitch, float wobbleRoll) {
        public static final Frame NONE = new Frame(-1, 0, 0, 0, 0, 0, 0);
    }

    private Entity active;
    private long lastFrame;
    private float zoom, height, lateral, pitch;

    public Frame update(Entity rider, float partial, boolean detached) {
        Entity mount = rider == null ? null : rider.getVehicle();
        var rig = RiderSeats.cameraRig(mount, rider);
        Profile profile = rig == null ? null : profile(rig.species());
        if (profile == null) {
            active = null;
            return Frame.NONE;
        }
        boolean flyingSpecies = switch (rig.species()) {
            case "raevyx", "cindervane", "ignivorus", "volitans" -> true;
            default -> false;
        };
        boolean water = mount.isInWater();
        boolean flying = flyingSpecies && !mount.onGround() && !water;
        boolean airOrWater = rig.species().equals("nulljaw")
                || (rig.species().equals("varasuchus") && water)
                || (flyingSpecies && (flying || water));

        if (active != mount) {
            active = mount;
            zoom = profile.ground();
            height = profile.groundHeight();
            lateral = pitch = 0;
            lastFrame = 0;
        }
        long now = System.nanoTime();
        double frames = lastFrame == 0 ? 1 : Math.clamp((now - lastFrame) / (1e9 / 60), 0, 4);
        lastFrame = now;
        float targetZoom = airOrWater ? profile.air() : profile.ground();
        if (rig.species().equals("ignivorus") && rig.clip().contains(".skyfall")) targetZoom = Math.max(targetZoom, 40);
        double targetLateral = airOrWater
                ? -(rig.bank() / 45) * profile.bank() * Math.min(mount.getDeltaMovement().horizontalDistance() * 2, 1.5)
                : 0;
        zoom = approach(zoom, targetZoom, profile.zoomRate(), frames);
        height = approach(height, airOrWater ? profile.airHeight() : profile.groundHeight(), .12, frames);
        lateral = approach(lateral, (float) targetLateral, .15, frames);
        pitch = approach(pitch, airOrWater ? profile.airPitch() : 0, .15, frames);

        float yawWobble = 0, pitchWobble = 0, rollWobble = 0;
        if (flying) {
            Vec3 velocity = mount.getDeltaMovement();
            Vec3 delta = new Vec3(mount.getX() - mount.xo, mount.getY() - mount.yo, mount.getZ() - mount.zo);
            double speed = Math.max(velocity.length(), delta.length());
            double downward = Math.max(-velocity.y, -delta.y);
            float intensity = (float) (Math.clamp((speed - 1.55) / 2.45, 0, 1)
                    * Math.clamp((downward - .45) / .9, 0, 1)
                    * Minecraft.getInstance().options.screenEffectScale().get());
            float fast = (mount.tickCount + partial) * 2.85f;
            float flutter = (mount.tickCount + partial) * 5.40f;
            yawWobble = (Mth.sin(fast) * .70f + Mth.sin(flutter + 1.4f) * .30f) * .55f * intensity;
            pitchWobble = (Mth.sin(fast + 2.1f) * .65f + Mth.sin(flutter + .3f) * .35f) * .38f * intensity;
            rollWobble = Mth.sin(fast + .8f) * .85f * intensity;
        }
        return new Frame(detached ? zoom : -1, detached ? height : 0, detached ? lateral : 0,
                detached ? pitch : 0, yawWobble, pitchWobble, rollWobble);
    }

    private static float approach(float from, float to, double rate, double frames) {
        return (float) (from + (to - from) * (1 - Math.pow(1 - rate, frames)));
    }
}
