package dev.moddedmc.companion.rig;

import net.minecraft.client.Minecraft;
import net.minecraft.client.CameraType;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.Vec3;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/** Released rider camera distances and dive wobble, driven by the mounted rig. */
public final class DragonCamera {
    record Profile(float ground, float air, float bank, float zoomRate,
                           float groundHeight, float airHeight, float airPitch) {}
    static Profile profile(String species) {
        return switch (species) {
            case "sylvestria" -> new Profile(8, 12, 5.5f, .05f, 0, 0, 0);
            case "hakuguma" -> new Profile(7, 7, 0, .05f, 0, 0, 0);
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

    public record Frame(float zoom, float height, float lateral, float forward, float pitch,
                        float wobbleYaw, float wobblePitch, float wobbleRoll) {
        public static final Frame NONE = new Frame(-1, 0, 0, 0, 0, 0, 0, 0);
    }

    private static CameraType previousPerspective;
    static boolean beaming(RiderSeats.CameraRig rig) {
        return rig != null && rig.species().equals("raevyx")
                && rig.beaming();
    }

    public static void register() {
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            var player = client.player;
            boolean beam = player != null && beaming(RiderSeats.cameraRig(player.getVehicle(), player));
            if (beam && previousPerspective == null) {
                previousPerspective = client.options.getCameraType();
                client.options.setCameraType(CameraType.FIRST_PERSON);
            } else if (!beam) restorePerspective(client);
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> restorePerspective(client));
    }

    private static void restorePerspective(Minecraft client) {
        if (previousPerspective != null) {
            client.options.setCameraType(previousPerspective);
            previousPerspective = null;
        }
    }

    static boolean sylvestriaAirOrWater(String flightClip, boolean water) {
        // Only the flight controller can request the aerial profile. Ground actions,
        // including the landing recovery, are on the movement controller.
        return water || switch (flightClip) {
            case "animation.sylvestria.takeoff", "animation.sylvestria.fly_glide",
                 "animation.sylvestria.landing", "animation.sylvestria.glide_down",
                 "animation.sylvestria.fly_idle", "animation.sylvestria.flap",
                 "animation.sylvestria.sprint_flap", "animation.sylvestria.clawing_air",
                 "animation.sylvestria.feather_flare_air" -> true;
            default -> false;
        };
    }

    private Entity active;
    private long lastFrame;
    private DetachedBlend detachedBlend;
    private float leanX, leanY, leanZ, tilt, beamForward, beamUp;

    public Frame update(Entity rider, float partial, boolean detached) {
        Entity mount = rider == null ? null : rider.getVehicle();
        var rig = RiderSeats.cameraRig(mount, rider, partial);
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
                || (rig.species().equals("sylvestria")
                    && sylvestriaAirOrWater(rig.clip(), water))
                || (rig.species().equals("varasuchus") && water)
                || (flyingSpecies && (flying || water));

        if (active != mount) {
            active = mount;
            detachedBlend = new DetachedBlend(profile.ground(), profile.groundHeight());
            leanX = leanY = leanZ = tilt = beamForward = beamUp = 0;
            lastFrame = 0;
        }
        long now = System.nanoTime();
        double frames = lastFrame == 0 ? 1 : Math.clamp((now - lastFrame) / (1e9 / 60), 0, 4);
        lastFrame = now;
        if (beaming(rig)) {
            if (detached) detachedBlend = new DetachedBlend(profile.ground(), profile.groundHeight());
            leanX = leanY = leanZ = tilt = 0;
            beamForward += (7.5f - beamForward) * .2f;
            beamUp += (2f - beamUp) * .2f;
            return new Frame(-1, beamUp, 0, beamForward, 0, 0, 0, 0);
        }
        beamForward = beamUp = 0;
        float targetZoom = airOrWater ? profile.air() : profile.ground();
        if (rig.species().equals("ignivorus") && rig.clip().contains(".skyfall")) targetZoom = Math.max(targetZoom, 40);
        double targetLateral = airOrWater
                ? -(rig.bank() / 45) * profile.bank() * Math.min(mount.getDeltaMovement().horizontalDistance() * 2, 1.5)
                : 0;
        var offsets = detachedBlend.sample(detached, now, targetZoom,
                airOrWater ? profile.airHeight() : profile.groundHeight(), (float) targetLateral,
                airOrWater ? profile.airPitch() : 0, profile.zoomRate());

        float yawWobble = 0, pitchWobble = 0, rollWobble = 0;
        if (flying) {
            Vec3 velocity = mount.getDeltaMovement();
            Vec3 delta = new Vec3(mount.getX() - mount.xo, mount.getY() - mount.yo, mount.getZ() - mount.zo);
            double speed = Math.max(velocity.length(), delta.length());
            double downward = Math.max(-velocity.y, -delta.y);
            double speedFactor = Math.clamp((speed - 1.55) / 2.45, 0, 1);
            double diveFactor = speedFactor * Math.clamp((downward - .45) / .9, 0, 1);
            float intensity = (float) (Math.max(diveFactor, speedFactor * rig.diveHold() / 60.0)
                    * Minecraft.getInstance().options.screenEffectScale().get());
            float fast = (mount.tickCount + partial) * 2.85f;
            float flutter = (mount.tickCount + partial) * 5.40f;
            yawWobble = (Mth.sin(fast) * .70f + Mth.sin(flutter + 1.4f) * .30f) * .55f * intensity;
            pitchWobble = (Mth.sin(fast + 2.1f) * .65f + Mth.sin(flutter + .3f) * .35f) * .38f * intensity;
            rollWobble = Mth.sin(fast + .8f) * .85f * intensity;
        }
        // The released first-person view banks about the rider's view axis, not the
        // mount's yaw axis. Lean is smoothed independently from third-person zoom.
        if (!detached && flying && rig.up() != null) {
            var look = new Quaternionf().rotationYXZ(
                    -rider.getViewYRot(partial) * Mth.DEG_TO_RAD,
                    rider.getViewXRot(partial) * Mth.DEG_TO_RAD, 0);
            var seatUp = new Vector3f((float)rig.up().x, (float)rig.up().y, (float)rig.up().z);
            float x = seatUp.dot(look.transform(new Vector3f(1, 0, 0)));
            float y = seatUp.dot(look.transform(new Vector3f(0, 1, 0)));
            float roll = x*x + y*y < 1e-6f ? 0 : (float)Math.toDegrees(Math.atan2(-x, y));
            float yawSpeed = Mth.wrapDegrees(mount.getYRot() - mount.yRotO);
            float mountPitch = Mth.lerp(partial, mount.xRotO, mount.getXRot());
            double rollLean = Math.sin(Math.toRadians(-roll)) * .25 * Math.min(Math.abs(roll)/45, 1);
            leanX = approach(leanX, (float)Math.clamp(rollLean - yawSpeed*.25, -1, 1), .03, frames);
            leanY = approach(leanY, (float)(Math.sin(Math.toRadians(mountPitch))*-.2), .03, frames);
            leanZ = approach(leanZ, (float)(Math.sin(Math.toRadians(mountPitch))*.3), .03, frames);
            tilt = approach(tilt, Math.clamp(yawSpeed*2, -12, 12), .03, frames);
            return new Frame(-1, leanY, leanX, leanZ, 0, yawWobble, pitchWobble, roll + tilt + rollWobble);
        }
        leanX = leanY = leanZ = tilt = 0;
        return new Frame(detached ? offsets.zoom() : -1, detached ? offsets.height() : 0,
                detached ? offsets.lateral() : 0, 0, detached ? offsets.pitch() : 0,
                yawWobble, pitchWobble, rollWobble);
    }

    record DetachedOffsets(float zoom, float height, float lateral, float pitch) {}

    // 0.9.88 FabricClientEventHandler.java:65-71,147-157 only updates the
    // controller in detached view; DragonRideCameraController.java:129-138
    // measures elapsed time between those updates, capped at four frames.
    static final class DetachedBlend {
        private DetachedOffsets offsets;
        private long lastUpdate;

        DetachedBlend(float groundZoom, float groundHeight) {
            offsets = new DetachedOffsets(groundZoom, groundHeight, 0, 0);
        }

        DetachedOffsets sample(boolean detached, long now, float zoom, float height,
                               float lateral, float pitch, float zoomRate) {
            if (!detached) return offsets;
            double frames = lastUpdate == 0 ? 1 : Math.clamp((now - lastUpdate) / (1e9 / 60), 0, 4);
            lastUpdate = now;
            offsets = new DetachedOffsets(approach(offsets.zoom(), zoom, zoomRate, frames),
                    approach(offsets.height(), height, .12, frames),
                    approach(offsets.lateral(), lateral, .15, frames),
                    approach(offsets.pitch(), pitch, .15, frames));
            return offsets;
        }
    }

    private static float approach(float from, float to, double rate, double frames) {
        return (float) (from + (to - from) * (1 - Math.pow(1 - rate, frames)));
    }
}
