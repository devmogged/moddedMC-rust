package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import com.google.gson.*;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.gizmos.Gizmos;
import net.minecraft.gizmos.GizmoStyle;
import net.minecraft.gizmos.TextGizmo;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;

/** Optional native AI diagnostic HUD and world gizmos. */
public final class DragonDebug {
    private static JsonObject brain, path, vision;
    private static final List<Box> boxes = new ArrayList<>();
    private static Object level;
    private static final int SNAPSHOT_TIMEOUT_TICKS = 40;
    private static long tick, brainUpdated, pathUpdated, visionUpdated;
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
                        brain = data;
                        brainUpdated = tick;
                    }
                    case "path" -> {
                        path = data;
                        pathUpdated = tick;
                    }
                    case "vision" -> {
                        vision = data;
                        visionUpdated = tick;
                    }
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
            if (brain != null && snapshotExpired(tick, brainUpdated)) {
                brain = null;
                page = chunk = 0;
            }
            if (path != null && snapshotExpired(tick, pathUpdated)) path = null;
            if (vision != null && snapshotExpired(tick, visionUpdated)) vision = null;
            boxes.removeIf(box -> tick >= box.deadline);
            boolean down = InputConstants.isKeyDown(InputConstants.KEY_F7);
            if (down && !pressed && client.gui.screen() == null) {
                abilityEnabled = !abilityEnabled;
                if (!abilityEnabled) boxes.clear();
            }
            pressed = down;
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> reset());
    }

    private static void clear() { brain = path = vision = null; page = chunk = 0; }
    static boolean snapshotExpired(long now, long updated) {
        return now - updated > SNAPSHOT_TIMEOUT_TICKS;
    }
    private static void reset() {
        clear();
        boxes.clear();
    }
    private static void resetWorld(Minecraft client) {
        if (level != client.level) {
            level = client.level;
            reset();
        }
    }
    private static JsonObject object(JsonElement e) { return e != null && e.isJsonObject() ? e.getAsJsonObject() : new JsonObject(); }
    private static Vec3 vec(JsonElement e) {
        if (e == null || !e.isJsonArray() || e.getAsJsonArray().size() != 3) return null;
        var a = e.getAsJsonArray();
        double x = a.get(0).getAsDouble(), y = a.get(1).getAsDouble(), z = a.get(2).getAsDouble();
        return Double.isFinite(x) && Double.isFinite(y) && Double.isFinite(z) ? new Vec3(x,y,z) : null;
    }
    private static void line(Vec3 a, Vec3 b, int color) {
        if (a != null && b != null && a.distanceToSqr(b) >= 1e-8)
            Gizmos.line(a,b,color,2).setAlwaysOnTop();
    }
    private static void marker(Vec3 p, double radius, int color) {
        if (p != null) Gizmos.cuboid(AABB.ofSize(p,radius*2,radius*2,radius*2),GizmoStyle.stroke(color,2)).setAlwaysOnTop();
    }
    private static void nodes(JsonElement e, double radius, int color) {
        if (e == null || !e.isJsonArray()) return;
        int count = 0;
        for (var node : e.getAsJsonArray()) {
            if (++count > 512) break;
            marker(vec(node),radius,color);
        }
    }
    private static int rgb(float r, float g, float b) {
        return 0xFF000000 | ((int)(r*255)<<16) | ((int)(g*255)<<8) | (int)(b*255);
    }
    private static final int CURRENT = rgb(1,.9f,.1f), TRAVERSED = rgb(1,.45f,.05f);
    static int pathColor(String mode, boolean landing) {
        if ("swim".equals(mode)) return rgb(.1f,.85f,1);
        if (landing) return rgb(1,.68f,.12f);
        return "flight".equals(mode) ? rgb(.75f,.35f,1) : rgb(.2f,1,.25f);
    }
    static int nodeColor(int index, int next, int color) {
        return index < next ? TRAVERSED : index == next ? CURRENT : color;
    }
    static int segmentColor(int previous, int next, int color) {
        return previous < next ? TRAVERSED : color;
    }
    private static void renderPath(JsonElement e, int next, int color) {
        if (e == null || !e.isJsonArray()) return;
        int index = 0;
        Vec3 previous = null;
        for (var node : e.getAsJsonArray()) {
            if (index >= 512) break;
            var p = vec(node);
            marker(p,.18,nodeColor(index,next,color));
            if (index > 0) line(previous,p,segmentColor(index-1,next,color));
            previous = p;
            index++;
        }
    }
    private static boolean flag(JsonObject object, String key) {
        var value = object.get(key);
        return value != null && !value.isJsonNull() && value.getAsBoolean();
    }
    static int awarenessColor(long age, String reason, boolean recognized) {
        return age > 4 || !"visible".equals(reason) ? 0xFFAAAAAA
            : recognized ? 0xFF45FF65 : 0xFFFFBB38;
    }
    private static Vec3 circlePoint(int plane, double angle, double radius) {
        double a = Math.cos(angle)*radius, b = Math.sin(angle)*radius;
        return plane == 0 ? new Vec3(a,0,b) : plane == 1 ? new Vec3(a,b,0) : new Vec3(0,a,b);
    }
    private static void sphere(Vec3 center, double radius, int color) {
        if (center == null || !Double.isFinite(radius) || radius < 0) return;
        for (int plane=0;plane<3;plane++) for (int i=0;i<48;i++) {
            line(center.add(circlePoint(plane,i*Math.PI/24,radius)),
                center.add(circlePoint(plane,(i+1)*Math.PI/24,radius)),color);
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
                var client = Minecraft.getInstance();
                var selected = client.level == null ? null : client.level.getEntity(path.get("entity").getAsInt());
                if (selected != null)
                    Gizmos.cuboid(selected.getBoundingBox().inflate(.05),GizmoStyle.stroke(0xFFFFFFFF,2)).setAlwaysOnTop();
                String mode = route.has("mode") ? route.get("mode").getAsString() : "";
                boolean landing = flag(path,"landing");
                boolean swim = "swim".equals(mode);
                nodes(route.get("candidates"),.055,rgb(.48f,.48f,.52f));
                nodes(route.get("closed"),.075,rgb(.1f,.5f,.75f));
                nodes(route.get("open"),.105,rgb(.45f,1,.15f));
                marker(vec(route.get("start")),.24,rgb(.1f,1,.65f));
                marker(vec(route.get("goal")),.30,flag(route,"reached") ? rgb(1,.45f,.9f) : rgb(1,.05f,.05f));
                // Older hosts send only remaining ground nodes.
                var next = route.get("next");
                renderPath(route.get("route"),next == null || next.isJsonNull() ? 0 : next.getAsInt(),pathColor(mode,landing));
                marker(vec(route.get("target")),swim ? .36 : landing ? .52 : .42,
                    swim ? rgb(.15f,.35f,1) : landing ? rgb(1,.92f,.25f) : rgb(1,.2f,.9f));
                if (swim) marker(vec(route.get("endpoint")),.30,rgb(.85f,1,1));
                marker(vec(path.get("combatTarget")),.42,rgb(1,.2f,.1f));
                if (brain != null && selected != null) {
                    var targetId = brain.get("target");
                    var target = targetId == null || targetId.isJsonNull() ? null
                        : client.level.getEntity(targetId.getAsInt());
                    var position = vec(path.get("combatTarget"));
                    int color = rgb(1,.12f,.08f);
                    if (target != null)
                        Gizmos.cuboid(target.getBoundingBox().inflate(.08),GizmoStyle.stroke(color,2)).setAlwaysOnTop();
                    else marker(position,.45,color);
                    line(selected.getBoundingBox().getCenter(),position,color);
                }
            }
            if (vision != null) {
                int layers = vision.get("layers").getAsInt();
                var eye = vec(vision.get("eye")); var forward = vec(vision.get("forward"));
                var memory = object(vision.get("memory"));
                if ((layers & 1) != 0 && eye != null && forward != null) {
                    marker(eye,.15,0xFF35E7EB);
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
                        if (!clear) marker(end,.08,0xFFFF4545);
                    }
                }
                if ((layers & 4) != 0) {
                    if (forward != null && memory.has("markers") && memory.get("markers").isJsonArray()) {
                        Vec3 right = new Vec3(forward.z,0,-forward.x);
                        right = right.lengthSqr()<1e-6 ? new Vec3(1,0,0) : right.normalize();
                        for (var element : memory.getAsJsonArray("markers")) {
                            var contact = object(element);
                            var position = vec(contact.get("position"));
                            if (position == null) continue;
                            int color = awarenessColor(contact.get("age").getAsLong(),
                                contact.get("reason").getAsString(),flag(contact,"recognized"));
                            marker(position,.2,color);
                            Vec3 start = position.add(0,.65,0).subtract(right.scale(.6));
                            line(start,start.add(right.scale(1.2)),0xFFAAAAAA);
                            Vec3 progress = start.add(0,.04,0);
                            double awareness = Math.clamp(contact.get("awareness").getAsDouble(),0,1);
                            line(progress,progress.add(right.scale(1.2*awareness)),color);
                            String label = Math.round(awareness*100)+"% "+(flag(contact,"recognized")?"recognized ":"")
                                +contact.get("reason").getAsString()+" "+contact.get("age").getAsLong()+"t";
                            Gizmos.billboardText(label,position.add(0,1,0),TextGizmo.Style.whiteAndCentered());
                        }
                    }
                }
                if ((layers & 8) != 0) {
                    var evidence = object(memory.get("projectileEvidence"));
                    var observed = vec(evidence.get("observed"));
                    var origin = vec(evidence.get("origin"));
                    if (observed != null && origin != null) {
                        double uncertainty = evidence.get("uncertainty").getAsDouble();
                        line(vec(evidence.get("previous")),observed,0xFF45FF65);
                        line(observed,vec(evidence.get("predicted")),0xFFFFBB38);
                        line(observed,origin,0xFFF05BFF);
                        marker(observed,.16,0xFF45FF65);
                        sphere(origin,uncertainty,0xFFF05BFF);
                        String label = String.format(Locale.ROOT,"Estimated source: %.0f%% +/-%.1fm",
                            evidence.get("confidence").getAsDouble()*100,uncertainty);
                        Gizmos.billboardText(label,origin.add(0,1,0),TextGizmo.Style.forColorAndCentered(0xFFFF88FF));
                    }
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
        if (!InputConstants.isKeyDown(InputConstants.KEY_LSHIFT)
            && !InputConstants.isKeyDown(InputConstants.KEY_RSHIFT)) return false;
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
