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

/** Scene-local machine actors. Reconstructed when the timeline is rewound. Never touches the live world. */
final class PonderActors {
    static final String ARM = "create:moddedmc/parts/arm/";
    static final String DEPLOYER = "create:moddedmc/parts/deployer/";
    static final String PACKAGER = "create:moddedmc/parts/logistics/packager/";

    record Cell(int x, int y, int z) {
        static Cell read(JsonObject j, String field) {
            int[] p = PonderScene.ints(j.getAsJsonArray(field));
            if (p.length != 3) throw new IllegalArgumentException("Expected three coordinates");
            return new Cell(p[0], p[1], p[2]);
        }
        long key() { return PonderPlayback.key(x,y,z); }
        Vector3f center() { return new Vector3f(x+.5f,y+.5f,z+.5f); }
        float speed(Map<Long, PonderPlayback.Live> blocks) {
            var b = blocks.get(key());
            return b == null ? 0 : b.speed;
        }
    }

    record Draw(Cell anchor, String name, String model, Vector3f position, Quaternionf rotation,
                float scale, ItemDisplayContext context, boolean halfTurn, float progress, float extension, boolean active,
                Integer tint) {
        Draw(Cell anchor, String name, String model, Vector3f position, Quaternionf rotation, float scale,
             ItemDisplayContext context, boolean halfTurn, float progress, float extension, boolean active) {
            this(anchor,name,model,position,rotation,scale,context,halfTurn,progress,extension,active,null);
        }
    }

    private final Map<Cell, Arm> arms = new LinkedHashMap<>();
    private final Map<Cell, Deployer> deployers = new LinkedHashMap<>();
    private final Map<Cell, Packager> packagers = new LinkedHashMap<>();
    private final Map<String, Draw> slots = new LinkedHashMap<>();
    private final Map<String, BeltItem> belts = new LinkedHashMap<>();
    private final List<Dropped> drops = new ArrayList<>();
    private final Map<Cell, LinkPulse> links = new LinkedHashMap<>();
    private final PonderPanels panels = new PonderPanels();

    private static boolean bool(JsonObject j,String key) { return j.has(key) && j.get(key).getAsBoolean(); }
    private static String str(JsonObject j,String key) { return j.get(key).getAsString(); }
    private static String item(JsonObject j) { return j.has("item") ? str(j,"item") : null; }
    private static Direction facing(JsonObject j,String key) {
        Direction d = Direction.byName(str(j,key));
        if (d == null) throw new IllegalArgumentException("Invalid direction");
        return d;
    }
    private static float rad(float degrees) { return degrees * Mth.DEG_TO_RAD; }
    private static Vector3f normal(Direction d) { return new Vector3f(d.getUnitVec3f()); }
    private static float yaw(Direction d) {
        return switch(d) { case NORTH -> 180; case WEST -> 90; case EAST -> 270; default -> 0; };
    }
    private static Quaternionf euler(float x,float y,float z) {
        return new Quaternionf().rotateY(rad(y)).rotateX(rad(x)).rotateZ(rad(z));
    }

    boolean apply(String op, JsonObject j, int tick) {
        switch (op) {
            case "bind_arm" -> {
                Cell c = Cell.read(j,"pos");
                arms.put(c,new Arm(c,points(j,"inputs"),points(j,"outputs"),bool(j,"ceiling")));
            }
            case "instruct_arm" -> {
                Arm arm = arms.get(Cell.read(j,"pos"));
                if (arm == null) throw new IllegalArgumentException("Arm not bound");
                arm.instruct(str(j,"phase"), PonderScene.integer(j,"index",-1),item(j),bool(j,"block_item"));
            }
            case "slot_item" -> {
                Cell c=Cell.read(j,"pos");
                String name="slot_"+PonderScene.integer(j,"slot",0), key=c+":"+name;
                if(item(j)==null) slots.remove(key);
                else {
                    Vector3f offset=PonderScene.vec(j,"offset");
                    Vector3f angles=PonderScene.vec(j,"angles");
                    slots.put(key,new Draw(c,name,item(j),c.center().add(offset),euler(angles.x,angles.y,angles.z),
                            j.get("scale").getAsFloat(),ItemDisplayContext.FIXED,false,0,0,true));
                }
            }
            case "bind_deployer" -> {
                Cell c=Cell.read(j,"pos");
                deployers.put(c,new Deployer(c,facing(j,"facing"),bool(j,"axis_along_first"),item(j),bool(j,"custom_tool_pose")));
            }
            case "move_deployer" -> {
                Deployer d=deployers.get(Cell.read(j,"pos"));
                if(d==null) throw new IllegalArgumentException("Deployer not bound");
                d.move(tick,j.get("distance").getAsFloat(),Math.max(1,PonderScene.integer(j,"ticks",1)));
            }
            case "bind_packager" -> {
                Cell c=Cell.read(j,"pos");
                packagers.put(c,new Packager(c,facing(j,"facing").getOpposite()));
            }
            case "packager" -> {
                Packager p=packagers.get(Cell.read(j,"pos"));
                if(p==null) throw new IllegalArgumentException("Packager not bound");
                String action=str(j,"action");
                if(action.equals("clear")) p.held=null;
                else if(action.equals("create") || action.equals("unpack")) {
                    p.start=tick;
                    p.inward=action.equals("unpack");
                    if(p.inward) p.inserted=item(j); else p.held=item(j);
                } else throw new IllegalArgumentException("Unknown packager action");
            }
            case "belt_item" -> {
                String action=str(j,"action");
                if(action.equals("remove_at")) {
                    Cell c=Cell.read(j,"pos");
                    belts.values().removeIf(b -> b.cell().equals(c));
                } else {
                    String id=str(j,"id");
                    if(action.equals("create")) {
                        List<Cell> path=new ArrayList<>();
                        for(var el:j.getAsJsonArray("path")) {
                            int[] p=PonderScene.ints(el.getAsJsonArray());
                            path.add(new Cell(p[0],p[1],p[2]));
                        }
                        if(path.isEmpty() || path.size()>128) throw new IllegalArgumentException("Invalid belt path");
                        BeltItem belt=new BeltItem(id,List.copyOf(path),item(j),PonderScene.integer(j,"count",1),bool(j,"package"));
                        if(j.has("saw")) belt.bindSaw(j.getAsJsonObject("saw"));
                        belts.put(id,belt);
                    } else {
                        BeltItem b=belts.get(id);
                        if(b==null) throw new IllegalArgumentException("Belt item not bound");
                        switch(action) {
                            case "stall" -> b.stalled=bool(j,"stalled");
                            case "change" -> { b.item=item(j); b.count=PonderScene.integer(j,"count",1); }
                            default -> throw new IllegalArgumentException("Unknown belt action");
                        }
                    }
                }
            }
            case "drop_item" -> {
                drops.add(new Dropped(item(j),PonderScene.vec(j,"position"),PonderScene.vec(j,"velocity")));
            }
            case "factory_panel" -> panels.apply(j);
            case "link_effect" -> {
                Cell c=Cell.read(j,"pos");
                links.put(c,new LinkPulse(c,tick,facing(j,"facing"),str(j,"face")));
            }
            default -> { return false; }
        }
        return true;
    }

    void tick(Map<Long,PonderPlayback.Live> blocks) {
        for(Arm arm:arms.values()) arm.tick(arm.cell.speed(blocks));
        for(BeltItem b:belts.values()) b.tick(blocks);
        for(Dropped d:drops) d.tick();
    }

    List<Draw> draws(float time,float partial) {
        List<Draw> out=new ArrayList<>(slots.values());
        for(Arm arm:arms.values()) arm.draw(out,partial);
        for(Deployer d:deployers.values()) d.draw(out,time);
        for(Packager p:packagers.values()) p.draw(out,time);
        for(BeltItem b:belts.values()) b.draw(out,partial);
        for(Dropped d:drops) d.draw(out,partial);
        panels.draw(out);
        return out;
    }

    record LinkPulse(Cell cell, int start, Direction facing, String face) {
        float age(float time) { return time-start; }
        // LinkWithBulbBlockEntity starts at 2, then chases zero by half each tick.
        static float glow(float age) {
            if (age < 0) return 0;
            int tick=(int)age;
            float before=(float)Math.scalb(2.0,-tick);
            return Mth.lerp(age-tick,before,before*.5f);
        }
        static int color(float glow) {
            return (int)(200*Math.clamp(1-2*(glow-.75f)*(glow-.75f),-1,1));
        }
        int sprite(float time) { return Math.clamp((int)age(time)*15/16,0,15); }
        Vector3f bulbOffset() {
            boolean wall=face.equals("wall");
            Vector3f offset=new Vector3f(wall?11/16f:5/16f,6/16f,wall?5/16f:11/16f).sub(.5f,.5f,.5f);
            float angle=wall?0:yaw(facing)*(face.equals("ceiling")?-1:1);
            return offset.rotateY(rad(angle)).add(.5f,.5f,.5f);
        }
        Quaternionf bulbRotation() {
            Direction direction=switch(face) {
                case "floor" -> Direction.UP;
                case "ceiling" -> Direction.DOWN;
                default -> facing;
            };
            float pitch=direction==Direction.UP?0:direction==Direction.DOWN?-180:-90;
            return euler(pitch,yaw(direction)+180,0);
        }
    }

    List<LinkPulse> linkPulses(float time) {
        return links.values().stream().filter(link->link.age(time)>=0&&link.age(time)<16).toList();
    }

    record Point(Vector3f position, Direction direction) {}
    private static List<Point> points(JsonObject j,String field) {
        List<Point> points=new ArrayList<>();
        for(var e:j.getAsJsonArray(field)) {
            JsonObject p=e.getAsJsonObject();
            points.add(new Point(PonderScene.vec(p,"point"),facing(p,"direction")));
        }
        if(points.size()>64) throw new IllegalArgumentException("Too many arm points");
        return List.copyOf(points);
    }

    /** Create 6.0.10 ArmAngleTarget and ArmBlockEntity's two-stage interpolation. */
    record Angles(float base,float lower,float upper,float head) {
        static Angles rest(float base) { return new Angles(base,135,45,0); }
        static Angles towards(Cell cell,Point point,boolean ceiling) {
            Vector3f origin=cell.center().add(0,ceiling?-.375f:.375f,0);
            Vector3f target=new Vector3f(point.position()).fma(.5f,normal(point.direction().getOpposite()));
            Vector3f diff=target.sub(origin);
            float horizontal=(float)Math.hypot(diff.x,diff.z);
            float base=(float)Math.toDegrees(Math.atan2(diff.x,diff.z))+180;
            float dy=ceiling?-diff.y:diff.y;
            if(ceiling) base=180-base;
            float a=14/16f,b=15/16f;
            float length=Math.max(1/8f, Math.min((float)Math.hypot(dy,horizontal), a+b));
            float lower=(float)Math.toDegrees(Math.acos(Math.clamp((a*a-b*b+length*length)/(2*a*length),-1,1))
                    +Math.atan2(dy,horizontal));
            float upper=(float)Math.toDegrees(Math.acos(Math.clamp((a*a+b*b-length*length)/(2*a*b),-1,1)));
            var transform=new Joint(origin,new Quaternionf().rotateX(ceiling?Mth.PI:0))
                    .turnY(base).turnX(lower).move(0,0,-a).turnX(upper-180).move(0,0,-b);
            var headDiff=new Vector3f(point.position()).sub(transform.pos());
            float head=(float)Math.toDegrees(Math.atan2(ceiling?-headDiff.y:headDiff.y,
                    Math.hypot(headDiff.x,headDiff.z)))-lower-upper-135;
            return new Angles(base,lower,upper,head);
        }
        Angles lerp(Angles other,float t) {
            return new Angles(Mth.rotLerp(t,base,other.base),Mth.lerp(t,lower,other.lower),
                    Mth.lerp(t,upper,other.upper),Mth.rotLerp(t,head,other.head));
        }
    }

    /** A rigid local chain: translating after rotation follows the preceding joint. */
    record Joint(Vector3f pos,Quaternionf rot) {
        Joint move(float x,float y,float z) { return new Joint(new Vector3f(pos).add(rot.transform(new Vector3f(x,y,z))),new Quaternionf(rot)); }
        Joint turnX(float a) { return new Joint(new Vector3f(pos),new Quaternionf(rot).rotateX(rad(a))); }
        Joint turnY(float a) { return new Joint(new Vector3f(pos),new Quaternionf(rot).rotateY(rad(a))); }
    }

    static final class Arm {
        final Cell cell;
        final List<Point> inputs,outputs;
        final boolean ceiling;
        Angles start=Angles.rest(0), target=start, previous=start, current=start;
        float previousBase;
        float progress=1;
        String held;
        boolean blockItem;
        Arm(Cell cell,List<Point> inputs,List<Point> outputs,boolean ceiling) {
            this.cell=cell;this.inputs=inputs;this.outputs=outputs;this.ceiling=ceiling;
        }
        void instruct(String phase,int index,String item,boolean block) {
            start=target;
            previousBase=target.base;
            List<Point> list=switch(phase) { case "MOVE_TO_INPUT" -> inputs; case "MOVE_TO_OUTPUT" -> outputs; default -> List.of(); };
            target=index>=0 && index<list.size()?Angles.towards(cell,list.get(index),ceiling):Angles.rest(previousBase);
            progress=0;held=item;blockItem=block;
        }
        void tick(float speed) {
            previous=current;
            progress=Math.min(1,progress+Math.min(256,Math.abs(speed))/1024);
            Angles rest=Angles.rest(previousBase);
            Angles hinge=progress<.5f?start.lerp(rest,progress*2):rest.lerp(target,progress*2-1);
            current=new Angles(Mth.rotLerp(progress,previousBase,target.base),hinge.lower,hinge.upper,hinge.head);
        }
        void draw(List<Draw> out,float partial) {
            Angles a=previous.lerp(current,partial);
            Joint base=new Joint(cell.center(),new Quaternionf().rotateX(ceiling?Mth.PI:0)).move(0,4/16f,0).turnY(a.base);
            Joint lower=base.move(0,2/16f,0).turnX(a.lower);
            Joint upper=lower.move(0,0,-14/16f).turnX(a.upper-180);
            Joint claw=upper.move(0,0,-15/16f).turnX(a.head-45);
            float grip=held==null?1/16f:blockItem?3/16f:5/64f;
            armPart(out,cell,"arm_base",ARM+"base",base,progress);
            armPart(out,cell,"arm_lower",ARM+"lower_body",lower,progress);
            armPart(out,cell,"arm_upper",ARM+"upper_body",upper,progress);
            var clawBody=ceiling?new Joint(claw.pos,new Quaternionf(claw.rot).rotateZ(Mth.PI)):claw;
            armPart(out,cell,"arm_claw",ARM+"claw_base",clawBody,progress);
            armPart(out,cell,"arm_grip_upper",ARM+"upper_claw_grip",claw.move(0,grip,-6/16f),progress);
            armPart(out,cell,"arm_grip_lower",ARM+"lower_claw_grip",claw.move(0,-grip,-6/16f),progress);
            if(held!=null) {
                Joint heldPose=claw.turnX(90).move(0,blockItem?-9/16f:-10/16f,0);
                out.add(new Draw(cell,"arm_item",held,heldPose.pos,heldPose.rot,blockItem?.5f:.625f,
                        ItemDisplayContext.FIXED,false,progress,0,true));
            }
        }
    }

    /** Create's arm partials are authored around the joint at model coordinate zero.
     * Item rendering instead subtracts half a block from each model coordinate. Undo
     * that centering in the joint's own axes before submitting the raw partial. */
    private static void armPart(List<Draw> out,Cell c,String name,String model,Joint joint,float progress) {
        var origin=joint.move(.5f,.5f,.5f);
        out.add(new Draw(c,name,model,origin.pos,origin.rot,1,ItemDisplayContext.NONE,false,progress,0,true));
    }

    private static void part(List<Draw> out,Cell c,String name,String model,Joint joint,float scale,float progress,float extension) {
        out.add(new Draw(c,name,model,joint.pos,joint.rot,scale,ItemDisplayContext.NONE,true,progress,extension,true));
    }

    static final class Deployer {
        final Cell cell;
        final Direction facing;
        final boolean first,custom;
        final String held;
        int start,ticks=1;
        float from,to;
        Deployer(Cell cell,Direction facing,boolean first,String held,boolean custom) {
            this.cell=cell;this.facing=facing;this.first=first;this.held=held;this.custom=custom;
        }
        float at(float time) { return Mth.lerp(Math.clamp((time-start)/ticks,0,1),from,to); }
        void move(int tick,float distance,int duration) { from=at(tick);to=from+distance;start=tick;ticks=duration; }
        void draw(List<Draw> out,float time) {
            float extension=at(time);
            var pos=cell.center().fma(extension,normal(facing));
            float pitch=facing==Direction.DOWN?90:facing==Direction.UP?-90:0;
            float handYaw=facing.getAxis()==Direction.Axis.X ? -yaw(facing) : yaw(facing);
            var rotation=euler(pitch,handYaw,0);
            part(out,cell,"deployer_hand",DEPLOYER+(held==null?"pointing":"holding"),new Joint(pos,rotation),1,0,extension);
            var pole=new Quaternionf(rotation);
            if(first^(facing.getAxis()==Direction.Axis.Z)) pole.rotateZ(Mth.HALF_PI);
            part(out,cell,"deployer_pole",DEPLOYER+"pole",new Joint(pos,pole),1,0,extension);
            if(held!=null) {
                Vector3f heldPos=new Vector3f(pos).fma(11/16f,normal(facing));
                float heldYaw=facing.getAxis().isVertical()?0:(yaw(facing)+180)%360;
                if(facing.getAxis()==Direction.Axis.X) heldYaw=yaw(facing);
                var heldRot=euler(-pitch,heldYaw,0);
                if(custom) {
                    heldPos.add(facing==Direction.DOWN?new Vector3f(0,0,1/8f):
                            facing==Direction.UP?new Vector3f(0,0,-1/8f):new Vector3f(0,-1/8f,0));
                    heldRot.rotateX(rad(-22.5f));
                }
                out.add(new Draw(cell,"deployer_item",held,heldPos,heldRot,custom?.75f:.5f,
                        custom?ItemDisplayContext.THIRD_PERSON_RIGHT_HAND:ItemDisplayContext.FIXED,true,0,extension,true));
            }
        }
    }

    static final class Packager {
        final Cell cell;
        final Direction facing;
        int start=-20;
        boolean inward;
        String held,inserted;
        Packager(Cell c,Direction d) {cell=c;facing=d;}
        static float tray(float remaining,boolean inward) {
            float p=Math.clamp((remaining-(inward?0:5))/15*2-1,-1,1);
            return (1-p*p)*(1-p*p);
        }
        void draw(List<Draw> out,float time) {
            float remaining=Math.clamp(20-(time-start),0,20);
            boolean open=remaining>(inward?1:5)&&remaining<20-(inward?5:1);
            float distance=tray(remaining,inward);
            float hatchYaw=facing.getAxis()==Direction.Axis.X?-yaw(facing):yaw(facing);
            var rotation=euler(facing==Direction.DOWN?90:facing==Direction.UP?-90:0,hatchYaw,0);
            part(out,cell,"packager_hatch",PACKAGER+(open?"hatch_open":"hatch_closed"),
                    new Joint(cell.center().fma(.49999f,normal(facing)),rotation),1,0,distance);
            var trayPos=cell.center().fma(distance,normal(facing));
            var trayRotation=euler(0,yaw(facing),0);
            part(out,cell,"packager_tray",PACKAGER+"tray",new Joint(trayPos,trayRotation),1,0,distance);
            String box=inward?(remaining>10?inserted:null):(remaining<10?held:null);
            if(box!=null) out.add(new Draw(cell,"packager_box",box,new Vector3f(trayPos).add(0,.125f,0),
                    trayRotation,1.49f,ItemDisplayContext.FIXED,false,0,distance,true));
        }
    }

    static final class BeltItem {
        final String id;
        final List<Cell> path;
        final boolean box;
        String item;
        int count;
        float previous,progress;
        boolean stalled,finished;
        Saw saw;
        record Product(String item,int count) {}
        static final class Saw {
            final int index,duration;
            final List<Product> products;
            float remaining,previousRemaining;
            boolean entered,applied,exported;
            Saw(int index,int duration,List<Product> products) {
                this.index=index;this.duration=duration;this.products=List.copyOf(products);
                remaining=previousRemaining=duration;
            }
            void tick(float rpm) {
                previousRemaining=remaining;
                if(rpm==0) return;
                remaining-=Math.clamp(Math.abs(rpm)/24,1,128);
                if(!applied && remaining<5) {
                    applied=true;remaining=previousRemaining=20;
                } else if(applied && remaining<=0) exported=true;
            }
            float offset(float partial,float rpm) {
                if(rpm==0) return .5f;
                float fraction=Math.clamp(Mth.lerp(partial,previousRemaining,remaining)/(applied?20:duration),.125f,1);
                return 1-(fraction+(applied?0:1))/2;
            }
        }
        BeltItem(String id,List<Cell> path,String item,int count,boolean box) {
            this.id=id;this.path=path;this.item=item;this.count=count;this.box=box;
        }
        void bindSaw(JsonObject j) {
            int index=path.indexOf(Cell.read(j,"pos")),duration=PonderScene.integer(j,"duration",50);
            if(index<=0||index>=path.size()-1||duration<=0||duration>1200) throw new IllegalArgumentException("Invalid belt saw");
            List<Product> products=new ArrayList<>();
            for(var e:j.getAsJsonArray("outputs")) {
                var p=e.getAsJsonObject();
                products.add(new Product(str(p,"item"),Math.clamp(PonderScene.integer(p,"count",1),1,64)));
            }
            if(products.isEmpty()||products.size()>8) throw new IllegalArgumentException("Invalid saw outputs");
            saw=new Saw(index,duration,products);
        }
        Cell cell() { return path.get(Math.min(path.size()-1,Math.round(progress))); }
        float sawRpm;
        void tick(Map<Long,PonderPlayback.Live> blocks) {
            previous=progress;
            if(stalled||finished) return;
            if(saw!=null && !saw.exported) {
                if(saw.entered) {
                    sawRpm=path.get(saw.index).speed(blocks);
                    saw.tick(sawRpm);
                    if(saw.exported) progress=previous=saw.index+.5f;
                    return;
                }
                if(progress+Math.abs(cell().speed(blocks))/480>=saw.index-.5f) {
                    saw.entered=true;progress=previous=saw.index-.5f;
                    sawRpm=path.get(saw.index).speed(blocks);
                    return;
                }
            }
            progress+=Math.abs(cell().speed(blocks))/480;
            if(progress>=path.size()-.5f) finished=true;
        }
        void draw(List<Draw> out,float partial) {
            if(finished||item==null) return;
            if(saw!=null && saw.entered && !saw.exported) {
                Cell c=path.get(saw.index);
                Vector3f direction=path.get(saw.index+1).center().sub(c.center()).normalize();
                Vector3f center=c.center().fma(saw.offset(partial,sawRpm)-.5f,direction).add(0,.3125f,0);
                var products=saw.applied?saw.products:List.of(new Product(item,count));
                Vector3f side=new Vector3f(-direction.z,0,direction.x);
                for(int i=0;i<products.size();i++) {
                    float lateral=products.size()==1?0:-.25f+.5f*i/(products.size()-1);
                    out.add(new Draw(c,"saw_"+id+"_"+i,products.get(i).item,new Vector3f(center).fma(lateral,side),
                            euler(90,0,0),.5f,ItemDisplayContext.FIXED,false,saw.offset(partial,sawRpm),0,saw.applied));
                }
                return;
            }
            float p=Math.max(0, Math.min(Mth.lerp(partial,previous,progress), path.size()-1));
            int i=(int)p;
            Vector3f pos=path.get(i).center().lerp(path.get(Math.min(i+1,path.size()-1)).center(),p-i);
            pos.y+=box?.6875f:.34375f;
            var products=saw!=null&&saw.exported?saw.products:List.of(new Product(item,count));
            int visual=0;
            for(int iProduct=0;iProduct<products.size();iProduct++) {
                Product product=products.get(iProduct);
                int copies=Math.min(4,1+(31-Integer.numberOfLeadingZeros(Math.max(1,product.count)))/2);
                for(int n=0;n<copies;n++) out.add(new Draw(cell(),"belt_"+id+"_"+visual++,product.item,new Vector3f(pos).add(iProduct*.2f,n*.035f,0),
                        euler(box?0:90,0,0),box?1.5f:.5f,ItemDisplayContext.FIXED,false,p,0,stalled));
            }
        }
    }

    static final class Dropped {
        final String item;
        final Vector3f velocity,position,previous;
        int age;
        Dropped(String item,Vector3f position,Vector3f velocity) {
            this.item=item;this.position=position;this.velocity=velocity;previous=new Vector3f(position);
        }
        void tick() {
            previous.set(position);
            age++;
            velocity.y-=.04f;
            position.add(velocity);
            if(position.y<1.125f) {
                position.y=1.125f;velocity.y*=-.5f;velocity.x*=.588f;velocity.z*=.588f;
            }
            velocity.mul(.98f);
        }
        void draw(List<Draw> out,float partial) {
            var pos=new Vector3f(previous).lerp(position,partial).add(0,.1f,0);
            out.add(new Draw(null,"dropped_"+item,item,pos,euler(0,(age+partial)*3,0),
                    .5f,ItemDisplayContext.GROUND,false,age,0,true));
        }
    }
}
