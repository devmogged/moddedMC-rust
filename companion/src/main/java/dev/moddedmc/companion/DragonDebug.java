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
    private static int page, chunk, capacity = 1;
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
                    case "brain" -> {
                        if (brain == null || !data.get("entity").equals(brain.get("entity"))) {
                            page = 0; chunk = 0;
                        }
                        brain = data; deadline = tick + 40;
                    }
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

    private static void clear() { brain = path = vision = null; page = chunk = 0; }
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
    private static double angle(double[] p, double distance, boolean retained, boolean vertical) {
        double end = p[1] / (p[1] + p[0]);
        double blend = Math.clamp((p[1] / (p[1] + distance) - end) / (1 - end), 0, 1);
        int index = vertical ? 4 : 2;
        return Math.min(vertical ? 89 : 150, p[index+1] + blend*(p[index]-p[index+1]) + (retained ? 12 : 0));
    }
    private static Vec3 point(Vec3 eye, Vec3 forward, Vec3 right, Vec3 up, double distance, double yaw, double pitch) {
        double y = Math.toRadians(yaw), p = Math.toRadians(pitch);
        return eye.add(forward.scale(Math.cos(y)*Math.cos(p)*distance))
            .add(right.scale(Math.sin(y)*Math.cos(p)*distance)).add(up.scale(Math.sin(p)*distance));
    }
    private static void boundary(Vec3 eye, Vec3 forward, JsonElement profile, boolean retained, int color) {
        if (profile == null || !profile.isJsonArray() || profile.getAsJsonArray().size()!=6) return;
        double[] p = new double[6];
        for (int i=0;i<6;i++) p[i]=profile.getAsJsonArray().get(i).getAsDouble();
        Vec3 right = new Vec3(forward.z,0,-forward.x);
        right = right.lengthSqr()<1e-6 ? new Vec3(1,0,0) : right.normalize();
        Vec3 up=forward.cross(right).normalize();
        for (int depth=1;depth<=8;depth++) {
            double d=p[0]*depth/8, previous=p[0]*(depth-1)/8;
            double h=angle(p,d,retained,false), v=angle(p,d,retained,true);
            if (depth%2==0) for (int step=0;step<24;step++) {
                double a=-1+step/12.0, b=-1+(step+1)/12.0;
                for (int side : new int[]{-1,1}) {
                    line(point(eye,forward,right,up,d,a*h,side*v),point(eye,forward,right,up,d,b*h,side*v),color);
                    line(point(eye,forward,right,up,d,side*h,a*v),point(eye,forward,right,up,d,side*h,b*v),color);
                }
            }
            for (int yaw=-1;yaw<=1;yaw++) for (int pitch=-1;pitch<=1;pitch++) {
                if (yaw==0 && pitch==0) continue;
                line(point(eye,forward,right,up,previous,yaw*angle(p,previous,retained,false),pitch*angle(p,previous,retained,true)),
                    point(eye,forward,right,up,d,yaw*h,pitch*v),color);
            }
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
                marker(vec(route.get("best")),0xFFFFAA00);
                marker(vec(route.get("goal")),0xFF55FFFF);
            }
            if (vision != null) {
                int layers = vision.get("layers").getAsInt();
                var eye = vec(vision.get("eye")); var forward = vec(vision.get("forward"));
                var memory = object(vision.get("memory"));
                if ((layers & 1) != 0 && eye != null && forward != null) {
                    marker(eye,0xFF35E7EB);
                    line(eye,eye.add(forward.scale(4)),0xFFFFFFFF);
                    boundary(eye,forward,vision.get("profile"),false,0xFF35E7EB);
                    boundary(eye,forward,vision.get("profile"),true,0xFF477EFF);
                }
                if ((layers & 2) != 0 && vision.has("rays") && vision.get("rays").isJsonArray()) {
                    for (var element : vision.getAsJsonArray("rays")) {
                        var ray=object(element);
                        boolean clear=ray.get("clear").getAsBoolean();
                        Vec3 end=vec(ray.get("to"));
                        line(vec(ray.get("from")),end,clear ? 0xFF45FF65 : 0xFFFF4545);
                        if (!clear) marker(end,0xFFFF4545);
                    }
                }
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
    private static final String[] PAGES = {"Overview","Behaviours","Memories","Pathing","Decisions"};
    private static void rows(List<String> lines, JsonObject data, String prefix) {
        for (var e : data.entrySet()) {
            if (e.getValue().isJsonObject()) rows(lines,e.getValue().getAsJsonObject(),prefix+e.getKey()+".");
            else if (!e.getValue().isJsonArray() || e.getValue().getAsJsonArray().size() <= 4)
                lines.add(prefix+e.getKey()+": "+e.getValue());
        }
    }
    private static List<String> pageLines() {
        var lines = new ArrayList<String>();
        var combat = object(brain.get("combat"));
        switch (page) {
            case 0 -> {
                for (var key : List.of("activity","sleep","order","hunger","maxHunger","hunting","tamed","target","navigating","flying","grounded"))
                    lines.add(key+": "+brain.get(key));
            }
            case 1 -> {
                var behaviours=brain.get("behaviours");
                if (behaviours!=null && behaviours.isJsonArray()) for (var element:behaviours.getAsJsonArray()) {
                    var goal=object(element);
                    String controls="";
                    for (var key:List.of("move","look","jump","target"))
                        if (goal.has(key)&&goal.get(key).getAsBoolean()) controls+=" "+key;
                    lines.add((goal.get("running").getAsBoolean()?"RUNNING ":"IDLE ")
                        +goal.get("name").getAsString()+" #"+goal.get("key")+" p"+goal.get("priority")+controls);
                }
                for (var key : List.of("ability","riderAbility","age","phase","guard"))
                    if (combat.has(key)) lines.add(key+": "+combat.get(key));
                rows(lines,object(combat.get("cooldowns")),"cooldown.");
            }
            case 2 -> rows(lines,vision == null ? new JsonObject() : object(vision.get("memory")),"");
            case 3 -> rows(lines,path == null ? new JsonObject() : object(path.get("route")),"");
            case 4 -> rows(lines,combat,"");
        }
        if (lines.isEmpty()) lines.add("No active native state");
        return lines;
    }
    public static boolean scroll(double delta) {
        var client=Minecraft.getInstance();
        if (brain == null || delta == 0 || client.player == null || client.gui.screen()!=null) return false;
        long window=client.getWindow().handle();
        if (GLFW.glfwGetKey(window,GLFW.GLFW_KEY_LEFT_SHIFT)!=GLFW.GLFW_PRESS
            && GLFW.glfwGetKey(window,GLFW.GLFW_KEY_RIGHT_SHIFT)!=GLFW.GLFW_PRESS) return false;
        if (!client.player.getMainHandItem().is(net.minecraft.world.item.Items.DEBUG_STICK)
            && !client.player.getOffhandItem().is(net.minecraft.world.item.Items.DEBUG_STICK)) return false;
        int chunks=Math.max(1,(pageLines().size()+capacity-1)/capacity);
        if (delta<0) {
            if (chunk+1<chunks) chunk++;
            else { page=(page+1)%PAGES.length; chunk=0; }
        } else if (chunk>0) chunk--;
        else {
            page=(page+PAGES.length-1)%PAGES.length;
            chunk=Math.max(0,(pageLines().size()+capacity-1)/capacity-1);
        }
        return true;
    }
    public static void drawHud(GuiGraphicsExtractor graphics) {
        if (brain == null) return;
        var font = Minecraft.getInstance().font;
        int width=Math.max(30,Math.min(310,graphics.guiWidth()-10));
        capacity=Math.max(1,(graphics.guiHeight()-30)/10);
        var lines=pageLines();
        int chunks=Math.max(1,(lines.size()+capacity-1)/capacity);
        chunk=Math.min(chunk,chunks-1);
        int first=chunk*capacity, end=Math.min(lines.size(),first+capacity);
        int y=10;
        graphics.fill(5,5,5+width,20+(end-first)*10,0xB0101218);
        String header=PAGES[page]+" "+(chunk+1)+"/"+chunks+" | "+brain.get("name")+" #"+brain.get("entity");
        graphics.text(font,font.plainSubstrByWidth(header,width-10),10,y,0xFF62D9FF,true);
        y+=10;
        for (int i=first;i<end;i++) {
            graphics.text(font,font.plainSubstrByWidth(lines.get(i),width-10),10,y,0xFFFFFFFF,true);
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
