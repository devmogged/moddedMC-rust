package dev.moddedmc.companion.rig;
import java.util.*;
final class MountedAbilityHudTest {
 private record Blit(String role,int x,int y,int u,int v,int w,int h,int tw,int th,float alpha) {}
 @org.junit.jupiter.api.Test
 void verifiedSeatStateAndTypedOriginalSpriteDraws() {
  var E=MountedHudState.Style.ENERGY;var V=MountedHudState.Style.DUAL_ENERGY;var I=MountedHudState.Style.CHARGE_AND_ENERGY;
  for(Float invalid:Arrays.asList(null,Float.NaN,Float.POSITIVE_INFINITY,1.001f,-.01f)) ok(MountedHudState.Sample.read(E,invalid,(byte)0,null,null)==null);
  ok(MountedHudState.Sample.read(E,.2f,null,null,null)==null);
  ok(MountedHudState.Sample.read(V,.2f,(byte)1,null,null)==null);
  ok(MountedHudState.Sample.read(V,.2f,(byte)1,(byte)2,null)==null);
  ok(MountedHudState.Sample.read(I,.2f,(byte)1,null,4)==null);
  ok(MountedHudState.linkedTo(9,9,9));
  ok(!MountedHudState.linkedTo(-1,9,9));
  ok(!MountedHudState.linkedTo(8,9,9));
  ok(!MountedHudState.linkedTo(9,8,9));
  ok(!MountedHudState.linkedTo(9,9,8));
  ok(MountedHudState.eligibleSeat(true,true,true,false));
  ok(!MountedHudState.eligibleSeat(false,true,true,false));
  ok(!MountedHudState.eligibleSeat(true,false,true,false));
  ok(!MountedHudState.eligibleSeat(true,true,false,false));
  ok(!MountedHudState.eligibleSeat(true,true,true,true));
  List<Blit> out=new ArrayList<>();
  var full=MountedHudState.Sample.read(E,1f,(byte)0,null,null);
  var state=new MountedHudState(full);state.update(E,full);paint(state,E,out,100);
  ok(out.stream().map(Blit::role).toList().equals(List.of("icon","base","overlay")));
  var fill=one(out,"base");ok(fill.x==69&&fill.y==135&&fill.w==182&&fill.h==30&&fill.tw==182);
  var low=MountedHudState.Sample.read(E,.1f,(byte)0,null,null);state.update(E,low,200);paint(state,E,out,200);
  ok(one(out,"base").w==173);ok(one(out,"red").alpha>0);
  var active=MountedHudState.Sample.read(E,.1f,(byte)1,null,null);state.update(E,active);paint(state,E,out,300);
  ok(out.stream().noneMatch(b->b.role.equals("red")));ok(out.stream().anyMatch(b->b.role.equals("white")));
  var water=MountedHudState.Sample.read(V,.4f,(byte)0,(byte)0,null);
  var poison=MountedHudState.Sample.read(V,.4f,(byte)1,(byte)1,null);
  state=new MountedHudState(water);state.update(V,water);paint(state,V,out,0);int waterWidth=one(out,"base").w;
  state.update(V,poison);paint(state,V,out,50);ok(one(out,"second").w==waterWidth);ok(out.stream().noneMatch(b->b.role.equals("icon")));
  var idle=MountedHudState.Sample.read(I,1f,(byte)0,null,0);
  state=new MountedHudState(idle);state.update(I,idle);paint(state,I,out,0);ok(out.stream().noneMatch(b->b.role.startsWith("charge")));
  var tier=MountedHudState.Sample.read(I,1f,(byte)0,null,3);
  for(int i=0;i<14;i++)state.update(I,tier);paint(state,I,out,225);
  var bar=one(out,"charge_base");ok(bar.x==96&&bar.y==94&&bar.w==128&&bar.h==32);
  ok(one(out,"three").w==128);ok(one(out,"charge_flash").tw==130);
  for(int i=0;i<16;i++)state.update(I,idle);paint(state,I,out,225);ok(out.stream().noneMatch(b->b.role.startsWith("charge")));

 }
 @org.junit.jupiter.api.Test
 void onFootToggleIsPerOfferedActionAndSurvivesRejoin() {
  var prefs=new MountedHudState.Visibility(); String saints="saintsdragons:toggle_dragon_ui";
  String other="other:toggle_dragon_ui"; var offers=Set.of(saints,other);
  ok(prefs.visible(saints)); ok(prefs.visible(other));
  ok(!prefs.toggle("other:unrelated", offers));
  ok(!prefs.toggle(saints,Set.of()));
  ok(prefs.toggle(saints,offers)); ok(!prefs.visible(saints)); ok(prefs.visible(other));
  ok(!prefs.toggle(saints,Set.of())); ok(!prefs.visible(saints)); // disconnect/no loaded pack
  ok(!prefs.visible(saints)); // same client, new connection
  ok(prefs.toggle(saints,offers)); ok(prefs.visible(saints)); ok(prefs.visible(other));
  ok(new MountedHudState.Visibility().visible(saints)); // new client
 }
 @org.junit.jupiter.api.Test
 void whiteGlowDecaysAfterReleaseAndSkipsDualEnergy() {
  for (var style : MountedHudState.Style.values()) {
   var on = new MountedHudState.Sample(.5f,true,false,0);
   var off = new MountedHudState.Sample(.5f,false,false,0);
   var state = new MountedHudState(off);
   List<Blit> out = new ArrayList<>();
   state.update(style,on,125);
   paint(state,style,out,125);
   if (style == MountedHudState.Style.DUAL_ENERGY) {
    ok(out.stream().noneMatch(b -> b.role.equals("white")));
    continue;
   }
   ok(Math.abs(one(out,"white").alpha-1f)<.0001f);
   state.update(style,off,175);
   paint(state,style,out,175);
   ok(Math.abs(one(out,"white").alpha-.85f)<.0001f);
   out.clear();
   state.paint(style,(r,x,y,u,v,w,h,tw,th,a) ->
       out.add(new Blit(r,x,y,u,v,w,h,tw,th,a)),320,180,.5f,175);
   ok(Math.abs(one(out,"white").alpha-.925f)<.0001f);
   for(int i=0;i<6;i++) state.update(style,off,225+50L*i);
   paint(state,style,out,475);
   ok(out.stream().noneMatch(b -> b.role.equals("white")));
  }
 }
 @org.junit.jupiter.api.Test
 void redWarningInterpolatesTicksAtLowEnergyUntilTheTriggerClears() {
  for (var style : MountedHudState.Style.values()) {
   var low = new MountedHudState.Sample(.249f,false,true,0);
   var state = new MountedHudState(low);
   List<Blit> out = new ArrayList<>();
   state.update(style,low,250);
   paint(state,style,out,750);
   ok(Math.abs(one(out,"red").alpha-1f)<.0001f);
   state.update(style,new MountedHudState.Sample(.25f,false,true,0),300);
   out.clear();
   state.paint(style,(r,x,y,u,v,w,h,tw,th,a) ->
       out.add(new Blit(r,x,y,u,v,w,h,tw,th,a)),320,180,.5f,300);
   ok(Math.abs(one(out,"red").alpha-.5f)<.0001f);
   paint(state,style,out,300);
   ok(out.stream().noneMatch(b -> b.role.equals("red")));
   state.update(style,new MountedHudState.Sample(.1f,true,true,0),350);
   paint(state,style,out,350);
   ok(out.stream().noneMatch(b -> b.role.equals("red")));
  }
 }
 static int count;
 private static void ok(boolean b){if(!b)throw new AssertionError("assertion "+(count+1));count++;}
 private static Blit one(List<Blit> x,String role){return x.stream().filter(b->b.role.equals(role)).findFirst().orElseThrow();}
 private static void paint(MountedHudState s,MountedHudState.Style style,List<Blit> x,long millis){x.clear();s.paint(style,(r,a,b,c,d,e,f,g,h,i)->x.add(new Blit(r,a,b,c,d,e,f,g,h,i)),320,180,1,millis);}
}
