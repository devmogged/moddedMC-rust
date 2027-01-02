package dev.moddedmc.companion.rig;

/** Rendering policy for mount-provided HUDs. Gameplay values always come from the tracked rig. */
final class MountedHudState {
    enum Style {
        ENERGY, DUAL_ENERGY, CHARGE_AND_ENERGY;
        static Style parse(String id) {
            return switch (id) { case "energy" -> ENERGY; case "dual_energy" -> DUAL_ENERGY;
                case "charge_and_energy" -> CHARGE_AND_ENERGY; default -> throw new IllegalArgumentException("Unknown mounted meter"); };
        }
    }
    record Sample(float energy, boolean active, boolean mode, int tier) {
        static Sample read(Style style, Float energy, Byte active, Byte mode, Integer tier) {
            if (energy == null || !Float.isFinite(energy) || energy < 0 || energy > 1
                    || !bit(active) || style == Style.DUAL_ENERGY && !bit(mode)
                    || style == Style.CHARGE_AND_ENERGY && (tier == null || tier < 0 || tier > 3)) return null;
            return new Sample(energy,active == 1,mode != null && mode == 1,tier == null ? 0 : tier);
        }
        private static boolean bit(Byte b) { return b != null && (b == 0 || b == 1); }
    }
    static boolean eligibleSeat(boolean first, boolean mountAlive, boolean riderAlive, boolean spectator) {
        return first && mountAlive && riderAlive && !spectator;
    }
    static boolean linkedTo(int localVehicle, int owner, int linkedVehicle) {
        return localVehicle >= 0 && localVehicle == owner && localVehicle == linkedVehicle;
    }

    /** Like the original client registry: default on, per-client lifetime, never a gameplay flag. */
    static final class Visibility {
        private final java.util.LinkedHashSet<String> hidden = new java.util.LinkedHashSet<>();
        boolean visible(String action) { return !hidden.contains(action); }
        boolean toggle(String action, java.util.Set<String> offers) {
            if (!offers.contains(action)) return false;
            if (!hidden.remove(action)) {
                // Only bindings opted in by installed packs can enter this set. Bound cross-server history.
                if (hidden.size() >= 128) hidden.remove(hidden.iterator().next());
                hidden.add(action);
            }
            return true;
        }
    }

    interface Draw { void blit(String role, int x, int y, int u, int v, int w, int h, int texW, int texH, float opacity); }
    private float before, after, prevCharge, charge, prevAlpha, alpha, prevFlash, flash;
    private float previousWhite, white, previousRed, red;
    private boolean wasFull, flashing;
    private Sample actual;
    MountedHudState(Sample s) { before=after=s.energy(); actual=new Sample(s.energy(),s.active(),s.mode(),0); }
    private static float approach(float from,float to,float down,float up) {
        return from < to ? Math.min(to,from+up) : Math.max(to,from-down);
    }
    void update(Style style, Sample s) {
        update(style, s, System.currentTimeMillis());
    }
    void update(Style style, Sample s, long millis) {
        previousRed = red;
        red = !s.active() && s.energy() < .25f ? pulse(millis,1000,.5f,.5f) : 0f;
        previousWhite = white;
        white = style == Style.DUAL_ENERGY ? 0f
                : s.active() ? pulse(millis,500,.6f,.4f)
                : Math.max(0f, white - .15f);
        before=after; after=approach(after,s.energy(),style == Style.ENERGY ? .05f : .04f,.02f);
        prevCharge=charge;prevAlpha=alpha;prevFlash=flash;
        if(actual.tier()==0 && s.tier()>0){prevCharge=charge=0;prevAlpha=alpha=1;flash=prevFlash=0;wasFull=false;}
        charge=approach(charge,s.tier()/3f,.15f,.08f); alpha=approach(alpha,s.tier()>0?1:0,.08f,.08f);
        boolean full=s.tier()==3 && charge>=.999f;
        if(full && !wasFull){flash=prevFlash=0;flashing=true;} wasFull=full;
        if(flashing){flash=Math.min(20,flash+1);if(flash>=20)flashing=false;}
        actual=s;
    }
    private static float lerp(float a,float b,float f){return a+(b-a)*f;}
    void paint(Style style, Draw draw, int width, int height, float partial, long millis) {
        int x=(width-182)/2,y=height-45;
        float frac=Math.clamp(partial,0f,1f);
        if(style!=Style.DUAL_ENERGY) {
            draw.blit("icon",x-17,y+7,0,0,16,16,16,16,1);
            float glow = lerp(previousWhite, white, frac);
            if (glow > .01f) draw.blit("white",x,y,0,0,182,30,182,30,glow);
        }
        int fill=Math.clamp(Math.round(182*lerp(before,after,frac)),0,182);
        if(fill>0)draw.blit(style==Style.DUAL_ENERGY && actual.mode()?"second":"base",x,y,0,0,fill,30,182,30,1);
        draw.blit("overlay",x,y,0,0,182,30,182,30,1);
        float warning = lerp(previousRed, red, frac);
        if (warning > .01f) draw.blit("red",x,y,0,0,182,30,182,30,warning);
        if(style!=Style.CHARGE_AND_ENERGY)return;
        float a=lerp(prevAlpha,alpha,frac); if(a<=.01f)return;
        float c=lerp(prevCharge,charge,frac); int cx=(width-128)/2,cy=height-86;
        draw.blit("charge_base",cx,cy,0,0,128,32,128,32,a);
        for(int i=0;i<3;i++){
            float layer=Math.clamp(c*3-i,0f,1f);int w=Math.clamp(Math.round(128*c),0,128);
            float strength=a*layer;
            if(i==2 && actual.tier()==3)strength=Math.clamp(strength+pulse(millis,900,0f,.08f),0f,1f);
            if(w>0 && layer>.01f)draw.blit(i==0?"one":i==1?"two":"three",cx,cy,0,0,w,32,128,32,strength);
        }
        float f=lerp(prevFlash,flash,frac); if((flashing||wasFull) && f>0 && f<20)draw.blit("charge_flash",cx-1,cy,0,0,130,32,130,32,a*(1-Math.abs(f/10-1)));
    }
    private static float pulse(long t,int period,float mid,float amp){
        return mid+amp*(float)Math.sin(Math.floorMod(t,period)*(Math.PI*2/period));
    }
}
