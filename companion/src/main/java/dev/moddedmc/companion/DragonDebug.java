package dev.moddedmc.companion;

import com.google.gson.*;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.gizmos.Gizmos;
import net.minecraft.gizmos.GizmoStyle;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;
import org.lwjgl.glfw.GLFW;

/** Optional native AI diagnostic HUD and world gizmos. */
public final class DragonDebug {
    private static JsonObject brain, path, vision;
    private static final List<Box> boxes = new ArrayList<>();
    private static Object level;
    private static long tick, deadline;
    private static boolean abilityEnabled, pressed;
    private record Box(AABB bounds, int color, long deadline) {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            if (!Companion.negotiated() || client.level == null) return;
            resetWorld(client);
            try {
                var data = JsonParser.parseString(new String(packet.bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                switch (data.get("type").getAsString()) {
                    case "clear" -> clear();
                    case "brain" -> { brain = data; deadline = tick + 40; }
                    case "path" -> path = data;
                    case "vision" -> vision = data;
                    case "ability" -> {
                        if (!abilityEnabled || boxes.size() >= 128) return;
                        var min = vec(data.get("min")); var max = vec(data.get("max"));
                        int ttl = data.get("ttl").getAsInt();
                        if (min != null && max != null && ttl > 0 && ttl <= 200)
                            boxes.add(new Box(new AABB(min,max), 0xFF000000 | data.get("color").getAsInt(), tick+ttl));
                    }
                    default -> {}
                }
            } catch (RuntimeException ignored) {}
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            resetWorld(client);
            if (client.level == null || client.isPaused()) return;
            tick++;
            if (tick >= deadline) clear();
            boxes.removeIf(box -> tick >= box.deadline);
            boolean down = GLFW.glfwGetKey(client.getWindow().handle(), GLFW.GLFW_KEY_F7) == GLFW.GLFW_PRESS;
            if (down && !pressed && client.gui.screen() == null) {
                abilityEnabled = !abilityEnabled;
                if (!abilityEnabled) boxes.clear();
            }
            pressed = down;
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> reset());
    }

    private static void clear() { brain = path = vision = null; }
    private static void reset() { clear(); boxes.clear(); abilityEnabled = pressed = false; }
    private static void resetWorld(Minecraft client) {
        if (level != client.level) { level = client.level; reset(); }
    }
    private static JsonObject object(JsonElement e) { return e != null && e.isJsonObject() ? e.getAsJsonObject() : new JsonObject(); }
    private static Vec3 vec(JsonElement e) {
        if (e == null || !e.isJsonArray() || e.getAsJsonArray().size() != 3) return null;
        var a = e.getAsJsonArray();
        double x = a.get(0).getAsDouble(), y = a.get(1).getAsDouble(), z = a.get(2).getAsDouble();
        return Double.isFinite(x) && Double.isFinite(y) && Double.isFinite(z) ? new Vec3(x,y,z) : null;
    }
    private static void line(Vec3 a, Vec3 b, int color) {
        if (a != null && b != null) Gizmos.line(a,b,color,2);
    }
    private static void marker(Vec3 p, int color) {
        if (p != null) Gizmos.cuboid(new AABB(p.x-.15,p.y-.15,p.z-.15,p.x+.15,p.y+.15,p.z+.15),GizmoStyle.stroke(color,2));
    }
    private static void nodes(JsonElement e, Vec3 previous, int color, boolean connect) {
        if (e == null || !e.isJsonArray()) return;
        int count = 0;
        for (var node : e.getAsJsonArray()) {
            if (++count > 512) break;
            var p = vec(node);
            marker(p,color);
            if (connect) line(previous,p,color);
            previous = p;
        }
    }
    public static void drawGizmos() {
        try {
            if (path != null) {
                var route = object(path.get("route"));
                var origin = vec(path.get("position"));
                nodes(route.get("route"),origin,0xFF55FF88,true);
                nodes(route.get("open"),null,0xFF55AAFF,false);
                nodes(route.get("closed"),null,0xFFFF5555,false);
                marker(vec(route.get("target")),0xFFFFFF55);
            }
            if (vision != null) {
                int layers = vision.get("layers").getAsInt();
                var eye = vec(vision.get("eye")); var forward = vec(vision.get("forward"));
                var memory = object(vision.get("memory"));
                if ((layers & 1) != 0 && eye != null && forward != null)
                    line(eye,eye.add(forward.scale(8)),0xFF55FFFF);
                if ((layers & 2) != 0) line(eye,vec(vision.get("target")),vision.has("visible") && !vision.get("visible").isJsonNull() && vision.get("visible").getAsBoolean() ? 0xFF55FF55 : 0xFFFF5555);
                if ((layers & 4) != 0) {
                    marker(vec(object(memory.get("track")).get("position")),0xFFFFAA00);
                    marker(vec(memory.get("attention")),0xFFAA55FF);
                }
                if ((layers & 8) != 0) {
                    marker(vec(memory.get("projectile")),0xFFFF5555);
                    marker(vec(memory.get("intercept")),0xFF55FFFF);
                }
            }
            for (var box : boxes) Gizmos.cuboid(box.bounds,GizmoStyle.stroke(box.color,2));
        } catch (RuntimeException ignored) {}
    }
    public static void drawHud(GuiGraphicsExtractor graphics) {
        if (brain == null) return;
        var font = Minecraft.getInstance().font;
        int y=8;
        graphics.fill(5,5,Math.min(310,graphics.guiWidth()-5),95,0xB0101218);
        for (var key : List.of("name","entity","hunger","hunting","tamed","target","navigating","flying")) {
            graphics.text(font,key+": "+brain.get(key),10,y,0xFFFFFFFF,true);
            y+=10;
        }
    }
    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc","debug_overlay"));
        static final StreamCodec<FriendlyByteBuf,Packet> CODEC = StreamCodec.of(
            (buf,p) -> buf.writeBytes(p.bytes),
            buf -> {
                if (buf.readableBytes()>65536) {buf.skipBytes(buf.readableBytes());return new Packet(new byte[0]);}
                byte[] b=new byte[buf.readableBytes()];buf.readBytes(b);return new Packet(b);
            });
        @Override public Type<Packet> type(){return TYPE;}
    }
}
