package dev.moddedmc.companion.rig;

import com.google.gson.JsonObject;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.UUID;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.nbt.ByteTag;
import net.minecraft.nbt.FloatTag;
import net.minecraft.nbt.IntTag;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.world.entity.Entity;

/** Optional server-pack mounted display. Does not draw or consume other actions for ordinary mounts. */
public final class MountedAbilityHud {
    record Notice(String state, String primary, String secondary) {}
    record Definition(MountedHudState.Style kind, String value, String active, String mode,
                      String charge, String toggle, Map<String,Identifier> sprites, Notice notice) {}
    record Tracked(Definition definition, CompoundTag data) {}
    private static ClientLevel world;
    private static UUID mount;
    private static Definition definition;
    private static MountedHudState state;
    private static MountedModeNotice modeNotice;
    private static final MountedHudState.Visibility visibility = new MountedHudState.Visibility();
    private MountedAbilityHud() {}
    private static String key(JsonObject json,String key) {
        var el=json.get(key);
        if(el==null || !el.isJsonPrimitive() || !el.getAsJsonPrimitive().isString())throw new IllegalArgumentException("Missing HUD property");
        String id=el.getAsString();
        if(id.length()>100 || !id.matches("[a-z0-9_.-]+:[a-z0-9_.-]+"))throw new IllegalArgumentException("Invalid HUD key");
        return id;
    }
    private static Notice readNotice(JsonObject def, String namespace) {
        try {
            if (!def.has("mode_notice")) return null;
            var notice = def.getAsJsonObject("mode_notice");
            String state = key(notice, "state");
            String primary = notice.get("primary").getAsString(), secondary = notice.get("secondary").getAsString();
            String prefix = "ui." + namespace + ".";
            if (!state.startsWith(namespace + ":") || !primary.startsWith(prefix) || !secondary.startsWith(prefix)
                    || primary.equals(secondary) || !primary.matches("[a-z0-9_.-]{1,100}") || !secondary.matches("[a-z0-9_.-]{1,100}")) return null;
            return new Notice(state, primary, secondary);
        } catch (RuntimeException ignored) { return null; }
    }
    static Definition read(JsonObject rig,ResourceManager resources,String rigNamespace) {
        if(!rig.has("ability_hud"))return null;
        // An unknown optional presentation must never discard the real geometry or equipment.
        try {
            var def=rig.getAsJsonObject("ability_hud");
            var style=MountedHudState.Style.parse(def.get("kind").getAsString());
            Set<String> roles=switch(style) {
                case ENERGY -> Set.of("base","overlay","white","red","icon");
                case DUAL_ENERGY -> Set.of("base","overlay","red","second");
                case CHARGE_AND_ENERGY -> Set.of("base","overlay","white","red","icon","charge_base","charge_flash","one","two","three");
            };
            var refs=def.getAsJsonObject("sprites");
            if (!refs.keySet().equals(roles))return null;
            var sprites=new HashMap<String,Identifier>();
            for(String role:roles){
                String raw=refs.get(role).getAsString();
                if(raw.length()>180 || !raw.matches("[a-z0-9_.-]+:textures/[a-z0-9_./-]+[.]png") || raw.contains("..") || raw.contains("//"))return null;
                var id=Identifier.tryParse(raw);
                if(id==null || resources.getResource(id).isEmpty())return null;
                sprites.put(role,id);
            }
            if (!key(def,"toggle").equals(rigNamespace+":toggle_dragon_ui")) return null;
            return new Definition(style,key(def,"value"),key(def,"active"),style==MountedHudState.Style.DUAL_ENERGY?key(def,"mode"):null,
                    style==MountedHudState.Style.CHARGE_AND_ENERGY?key(def,"charge"):null,key(def,"toggle"),Map.copyOf(sprites),readNotice(def,rigNamespace));
        } catch(RuntimeException ignored){return null;}
    }
    private static Float unit(CompoundTag tag,String key){return tag.get(key) instanceof FloatTag ? tag.getFloatOr(key,Float.NaN) : null;}
    private static Integer tier(CompoundTag tag,String key){return key!=null && tag.get(key) instanceof IntTag ? tag.getIntOr(key,-1):null;}
    private static Byte bit(CompoundTag tag,String key){return key!=null && tag.get(key) instanceof ByteTag ? tag.getByteOr(key,(byte)-1):null;}
    private static void clear(){world=null;mount=null;definition=null;state=null;modeNotice=null;}
    public static void register() {
        // DisplayRigs references GeckoLib. A client without that optional dependency
        // must still start and join servers that have no animated mounts.
        if (!FabricLoader.getInstance().isModLoaded("geckolib")) return;
        ClientTickEvents.END_CLIENT_TICK.register(MountedAbilityHud::tick);
        ClientPlayConnectionEvents.DISCONNECT.register((handler,client)->{DisplayRigs.clearHudBody();clear();});
    }
    private static void tick(Minecraft client) {
        Entity v=client.player==null?null:client.player.getVehicle();
        var tracked=DisplayRigs.mountedHud(v);
        if(tracked==null){clear();return;}
        var d=tracked.definition();var data=tracked.data();
        var sample=MountedHudState.Sample.read(d.kind(),unit(data,d.value()),bit(data,d.active()),bit(data,d.mode()),tier(data,d.charge()));
        if(sample==null){clear();return;}
        if(client.level!=world || !v.getUUID().equals(mount) || d!=definition || state==null) {
            clear(); world=client.level; mount=v.getUUID(); definition=d;state=new MountedHudState(sample);
            if (d.notice()!=null) modeNotice=new MountedModeNotice();
        }
        if (modeNotice!=null) modeNotice.sample(bit(data,d.notice().state()),System.currentTimeMillis());
        state.update(d.kind(),sample);
    }
    public static boolean toggle(Minecraft client,String action) {
        if (client.player == null || client.level == null || client.gui.screen() != null
                || !action.endsWith(":toggle_dragon_ui")
                || !FabricLoader.getInstance().isModLoaded("geckolib")) return false;
        // The original F4 preference can be set on foot. It does not draw over ordinary mounts.
        return visibility.toggle(action, DisplayRigs.mountedHudToggles());
    }
    public static void draw(GuiGraphicsExtractor g,float partial){
        var client=Minecraft.getInstance();
        var vehicle=client.player==null?null:client.player.getVehicle();
        if(state==null || definition==null || client.player==null || client.player.isSpectator() || !client.player.isAlive() || client.gui.hud.isHidden() || client.level!=world || vehicle==null || !vehicle.isAlive() || vehicle.getFirstPassenger()!=client.player || !vehicle.getUUID().equals(mount))return;
        var d=definition;
        long now=System.currentTimeMillis();
        if (modeNotice!=null && modeNotice.showing(now)) {
            var n=d.notice();
            var label=net.minecraft.network.chat.Component.translatable(modeNotice.secondary()?n.secondary():n.primary());
            var frame=modeNotice.frame(now,g.guiWidth(),g.guiHeight(),client.font.width(label));
            if(frame!=null) {
                int x=frame.x(), y=frame.y(), w=frame.width(), border=frame.border();
                g.fill(x,y-2,x+w,y+12,frame.background());
                g.fill(x,y-2,x+w,y-1,border);g.fill(x,y+11,x+w,y+12,border);
                g.fill(x,y-2,x+1,y+12,border);g.fill(x+w-1,y-2,x+w,y+12,border);
                g.text(client.font,label,x+6,y,frame.text(),false);
            }
        }
        if (!visibility.visible(d.toggle())) return;
        state.paint(d.kind(),(role,x,y,u,v,w,h,tw,th,a)->{
            int tint=(Math.clamp(Math.round(255*a),0,255)<<24)|0xffffff;
            g.blit(GuiPipeline.TEXTURED,d.sprites().get(role),x,y,u,v,w,h,tw,th,tint);
        },g.guiWidth(),g.guiHeight(),partial, System.currentTimeMillis());
    }
}
