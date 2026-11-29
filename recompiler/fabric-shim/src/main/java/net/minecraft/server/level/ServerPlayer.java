package net.minecraft.server.level;

import java.util.Set;
import java.util.UUID;

import com.mojang.authlib.GameProfile;

import moddedmc.rt.Host;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.Relative;

/** shortcut: a view over a host handle valid for one command only; expired handles never resolve to another player. */
public class ServerPlayer {
    private final int handle;

    public ServerPlayer(int handle) {
        this.handle = handle;
    }

    public int handle() {
        return handle;
    }

    public GameProfile getGameProfile() {
        String id = Host.text(Host.TEXT_PLAYER_UUID, handle);
        if (id == null) {
            throw new UnsupportedOperationException("this server does not expose player UUIDs to Fabric mods");
        }
        return new GameProfile(UUID.fromString(id), Host.text(Host.TEXT_PLAYER_NAME, handle));
    }

    public ServerLevel level() {
        return new ServerLevel(Host.text(Host.TEXT_PLAYER_DIMENSION, handle));
    }

    public double getX() {
        return Host.playerNum(handle, Host.NUM_X);
    }

    public double getY() {
        return Host.playerNum(handle, Host.NUM_Y);
    }

    public double getZ() {
        return Host.playerNum(handle, Host.NUM_Z);
    }

    public float getYRot() {
        return (float) Host.playerNum(handle, Host.NUM_YAW);
    }

    public float getXRot() {
        return (float) Host.playerNum(handle, Host.NUM_PITCH);
    }

    public void sendSystemMessage(Component message) {
        Host.sendMessage(handle, message.getString());
    }

    /** Relative position and rotation resolve as in PositionMoveRotation.calculateAbsolute. */
    public boolean teleportTo(ServerLevel level, double x, double y, double z, Set<Relative> relatives, float yaw,
            float pitch, boolean resetCamera) {
        // shortcut: the host teleport always clears velocity, so flags that keep it cannot be honoured.
        if (relatives.contains(Relative.DELTA_X) || relatives.contains(Relative.DELTA_Y)
                || relatives.contains(Relative.DELTA_Z)) {
            throw new UnsupportedOperationException("teleportTo cannot keep the player's velocity on this server");
        }
        if (relatives.contains(Relative.X)) {
            x += getX();
        }
        if (relatives.contains(Relative.Y)) {
            y += getY();
        }
        if (relatives.contains(Relative.Z)) {
            z += getZ();
        }
        if (relatives.contains(Relative.Y_ROT)) {
            yaw += getYRot();
        }
        if (relatives.contains(Relative.X_ROT)) {
            pitch += getXRot();
        }
        return Host.teleport(handle, level.dimension().identifier().toString(), x, y, z, yaw, pitch);
    }
}
