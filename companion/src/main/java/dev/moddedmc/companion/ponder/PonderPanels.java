package dev.moddedmc.companion.ponder;

import com.google.gson.JsonObject;
import net.minecraft.core.Direction;
import net.minecraft.util.Mth;
import net.minecraft.world.item.ItemDisplayContext;
import org.joml.Quaternionf;
import org.joml.Vector3f;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Factory-panel geometry in the virtual scene, with half-block ingredient routing. */
final class PonderPanels {
    private static final String PREFIX = "create:moddedmc/parts/logistics/factory/";
    private static final List<String> SLOTS = List.of("top_left","top_right","bottom_left","bottom_right");
    record Key(PonderActors.Cell cell,int slot) {
        Vector3f offset() { return new Vector3f(slot%2==0?.5f:0,0,slot<2?.5f:0); }
    }
    record Mount(float pitch,float yaw) {
        static Mount read(JsonObject j) {
            String face=j.get("face").getAsString(), facing=j.get("facing").getAsString();
            float pitch=switch(face) {case "floor" -> 0; case "ceiling" -> 180; case "wall" -> 90;
                default -> throw new IllegalArgumentException("Invalid panel face");};
            float yaw=switch(facing) {case "north" -> 180; case "south" -> 0; case "west" -> -90; case "east" -> 90;
                default -> throw new IllegalArgumentException("Invalid panel facing");};
            return new Mount(pitch,yaw+(face.equals("ceiling")?180:0));
        }
        Quaternionf rotation() { return new Quaternionf().rotateY(yaw*Mth.DEG_TO_RAD).rotateX(pitch*Mth.DEG_TO_RAD).rotateY(Mth.PI); }
        Quaternionf filterRotation() { return new Quaternionf().rotateY((yaw+180)*Mth.DEG_TO_RAD).rotateX((90-pitch)*Mth.DEG_TO_RAD); }
    }
    static final class Panel {
        final Key key;
        final Mount mount;
        final String item;
        final List<Key> sources=new ArrayList<>();
        int count;
        Panel(Key key, Mount mount, String item, int count) { this.key=key;this.mount=mount;this.item=item;this.count=count; }
        Vector3f point(Vector3f local) { return key.cell().center().add(mount.rotation().transform(local)); }
        Vector3f slotCenter() { return point(key.offset().add(-.25f,-.40625f,-.25f)); }
    }
    final Map<Key,Panel> panels=new LinkedHashMap<>();
    private static Key key(JsonObject j,String pos,String slot) {
        int i=SLOTS.indexOf(j.get(slot).getAsString());
        if(i<0) throw new IllegalArgumentException("Invalid panel slot");
        return new Key(PonderActors.Cell.read(j,pos),i);
    }
    void apply(JsonObject j) {
        Key key=key(j,"pos","slot");
        switch(j.get("action").getAsString()) {
            case "filter" -> panels.put(key,new Panel(key,Mount.read(j),j.get("item").getAsString(),
                    PonderScene.integer(j,"count",0)));
            case "count" -> require(key).count=PonderScene.integer(j,"count",0);
            case "connect" -> {
                Key target=key(j,"target","target_slot");
                require(target);
                Panel panel=require(key);
                if(!panel.sources.contains(target)) panel.sources.add(target);
            }
            default -> throw new IllegalArgumentException("Invalid panel action");
        }
    }
    private Panel require(Key key) {
        Panel p=panels.get(key);
        if(p==null) throw new IllegalArgumentException("Unbound factory panel "+key);
        return p;
    }

    void draw(List<PonderActors.Draw> out) {
        for(Panel panel:panels.values()) {
            Key key=panel.key;
            var c=key.cell();
            var modelRotation=panel.mount.rotation().rotateY(Mth.PI);
            String name="panel_"+SLOTS.get(key.slot());
            boolean active=panel.count>0;
            out.add(new PonderActors.Draw(c,name,PREFIX+(active?"panel_with_bulb":"panel"),
                    panel.point(key.offset()),modelRotation,1,ItemDisplayContext.NONE,true,panel.count,0,active));
            if(active) out.add(new PonderActors.Draw(c,name+"_bulb",PREFIX+"bulb_light",
                    panel.point(key.offset()),modelRotation,1,ItemDisplayContext.NONE,true,panel.count,0,true));
            var filterRotation=panel.mount.filterRotation();
            float scale=.5f*(.5f+1/64f);
            Vector3f filterPos=panel.slotCenter().add(filterRotation.transform(new Vector3f(0,0,-.15f*scale)));
            out.add(new PonderActors.Draw(c,name+"_filter",panel.item,filterPos,filterRotation,scale,
                    ItemDisplayContext.FIXED,true,panel.count,0,active));
            int index=0;
            for(Key source:panel.sources) {
                Panel from=require(source);
                List<Direction> route=route(panel,from);
                int x=0,z=0,n=0;
                for(Direction d:route) {
                    x+=d.getStepX();z+=d.getStepZ();
                    String kind=n==0?"arrow":"line";
                    String model=PREFIX+"connections/"+kind+"_"+d.getOpposite().getName();
                    // These released scenes start with satisfied and promised-satisfied saved.
                    int tint=active?0x9EFF7F:0x888898;
                    float h=(2+(d.getStepX()!=0?.125f:0))/512;
                    var pos=panel.point(key.offset().add(.25f+x*.5f,h,.25f+z*.5f));
                    out.add(new PonderActors.Draw(c,name+"_connection_"+index+"_"+n,model,pos,
                            modelRotation,1,ItemDisplayContext.NONE,true,panel.count,0,active,tint));
                    n++;
                }
                index++;
            }
        }
    }

    /** Release bend-mode selection, excluding the destination panel from the collision check. */
    List<Direction> route(Panel receiver,Panel source) {
        var delta=receiver.key.cell().center().sub(source.key.cell().center());
        receiver.mount.rotation().invert().transform(delta);
        delta.add(receiver.key.offset()).sub(source.key.offset());
        int dx=Math.round(delta.x*2),dz=Math.round(delta.z*2);
        if(Math.abs(dx)+Math.abs(dz)>128) throw new IllegalArgumentException("Panel route too long");
        for(int mode=0;mode<=4;mode++) {
            var path=candidate(dx,dz,mode);
            if(mode==4) return path;
            Vector3f point=receiver.slotCenter();
            boolean blocked=false;
            for(int i=0;i<path.size()-1;i++) {
                var d=path.get(i);
                point.add(receiver.mount.rotation().transform(new Vector3f(d.getStepX()*.5f,0,d.getStepZ()*.5f)));
                for(Panel other:panels.values()) {
                    if(other!=receiver && other!=source && other.slotCenter().distanceSquared(point)<1e-5f) {
                        blocked=true;break;
                    }
                }
                if(blocked) break;
            }
            if(!blocked) return path;
        }
        throw new AssertionError();
    }

    static List<Direction> candidate(int dx,int dz,int mode) {
        int firstX=0,firstZ=0;
        if(mode>1) {
            firstX=((dx>0)^(mode%2==1))?Math.floorDiv(dx,2):-Math.floorDiv(-dx,2);
            firstZ=((dz>0)^(mode%2==0))?Math.floorDiv(dz,2):-Math.floorDiv(-dz,2);
        }
        List<Direction> result=new ArrayList<>();
        Direction current=null;
        for(int[] remaining:List.of(new int[]{firstX,firstZ},new int[]{dx-firstX,dz-firstZ})) {
            int x=remaining[0],z=remaining[1];
            boolean zPreferred=mode==4?Math.abs(z)>Math.abs(x):mode%2==1;
            List<Direction> order=zPreferred?List.of(Direction.SOUTH,Direction.NORTH,Direction.WEST,Direction.EAST):
                    List.of(Direction.WEST,Direction.EAST,Direction.SOUTH,Direction.NORTH);
            for(int i=0;i<128&&(x!=0||z!=0);i++) {
                Direction previous=current;
                for(Direction d:order) {
                    if(previous!=null&&previous.getOpposite()==d) continue;
                    if(current==null||distance(x,z,d)<distance(x,z,current)) current=d;
                }
                if(current==null) throw new IllegalArgumentException("Invalid panel route");
                x+=current.getStepX();z+=current.getStepZ();result.add(current);
            }
        }
        return List.copyOf(result);
    }
    private static int distance(int x,int z,Direction d) {return Math.abs(x+d.getStepX())+Math.abs(z+d.getStepZ());}
}
