package dev.moddedmc.companion.ponder;

import net.minecraft.core.Direction;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;

import static org.junit.jupiter.api.Assertions.*;

class PonderActorsTest {
    @Test
    void armRunsTwoStageReleaseMotionAndKeepsTheHeldItem() {
        var c=new PonderActors.Cell(3,1,5);
        var input=new PonderActors.Point(new Vector3f(3.5f,1.875f,1.5f),Direction.DOWN);
        var output=new PonderActors.Point(new Vector3f(3.5f,1.0625f,3.5f),Direction.DOWN);
        var arm=new PonderActors.Arm(c,List.of(input),List.of(output),false);
        arm.instruct("MOVE_TO_INPUT",0,null,false);
        for(int i=0;i<16;i++) arm.tick(64);
        assertEquals(1,arm.progress);
        assertEquals(PonderActors.Angles.towards(c,input,false).lower(),arm.current.lower(),1e-5);
        arm.instruct("SEARCH_OUTPUTS",-1,"minecraft:chicken",false);
        for(int i=0;i<16;i++) arm.tick(64);
        assertEquals(135,arm.current.lower(),1e-5);
        arm.instruct("MOVE_TO_OUTPUT",0,"minecraft:chicken",false);
        for(int i=0;i<8;i++) arm.tick(64);
        assertEquals(.5f,arm.progress);
        assertEquals(135,arm.current.lower(),1e-5);
        for(int i=0;i<8;i++) arm.tick(64);
        var draws=new ArrayList<PonderActors.Draw>();
        arm.draw(draws,1);
        assertEquals(7,draws.size());
        assertEquals("minecraft:chicken",draws.getLast().model());
        assertEquals(.625f,draws.getLast().scale());
        assertTrue(draws.stream().allMatch(d->d.position().isFinite()&&d.rotation().isFinite()));
        assertEquals(PonderActors.Angles.towards(c,output,false).upper(),arm.current.upper(),1e-5);
        // Models are centred by the item renderer; recover their original joint origins.
        var joints=draws.subList(0,4).stream()
                .map(d->new Vector3f(d.position()).sub(d.rotation().transform(new Vector3f(.5f,.5f,.5f))))
                .toList();
        assertTrue(draws.subList(0,4).stream().noneMatch(PonderActors.Draw::halfTurn));
        assertEquals(14/16f, joints.get(1).distance(joints.get(2)), 1e-5);
        assertEquals(15/16f, joints.get(2).distance(joints.get(3)), 1e-5);
    }

    @Test
    void deployerAdvancesAndRetractsOnTheScriptClock() {
        var d=new PonderActors.Deployer(new PonderActors.Cell(5,2,3),Direction.DOWN,true,"farmersdelight:iron_knife",true);
        d.move(200,1,30);
        assertEquals(.5f,d.at(215),1e-6);
        d.move(230,-1,30);
        assertEquals(.5f,d.at(245),1e-6);
        assertEquals(0,d.at(260),1e-6);
        var draws=new ArrayList<PonderActors.Draw>();
        d.draw(draws,245);
        assertEquals(3,draws.size());
        assertEquals(3.625f,draws.getLast().position().z,1e-6);
        assertEquals(.75f,draws.getLast().scale(),1e-6);
    }

    @Test
    void packagerTrayMatchesReleaseCurve() {
        assertEquals(0,PonderActors.Packager.tray(20,false));
        assertEquals(1,PonderActors.Packager.tray(12.5f,false));
        assertEquals(1,PonderActors.Packager.tray(7.5f,true));
        assertEquals(0,PonderActors.Packager.tray(0,true));
    }

    @Test
    void stockLinkPulseDecaysAndSpriteAdvancesOnSceneClock() {
        var pulse=new PonderActors.LinkPulse(new PonderActors.Cell(3,3,5),135,Direction.EAST,"floor");
        assertEquals(2,PonderActors.LinkPulse.glow(pulse.age(135)),1e-6);
        assertEquals(1,PonderActors.LinkPulse.glow(pulse.age(136)),1e-6);
        assertEquals(.125f,PonderActors.LinkPulse.glow(pulse.age(139)),1e-6);
        assertEquals(14,pulse.sprite(150));
        assertEquals(200,PonderActors.LinkPulse.color(.75f));
    }

    @Test
    void sawUsesConvertedRecipeDurationThenExportsBothOutputs() {
        var saw=new PonderActors.BeltItem.Saw(2,50,List.of(
                new PonderActors.BeltItem.Product("farmersdelight:chicken_cuts",2),
                new PonderActors.BeltItem.Product("minecraft:bone_meal",1)));
        for(int i=0;i<8;i++) saw.tick(-128);
        assertFalse(saw.applied);
        assertTrue(saw.offset(1,-128)<.5f);
        saw.tick(-128);
        assertTrue(saw.applied);
        assertEquals(20,saw.remaining);
        assertEquals(.5f,saw.offset(1,-128),1e-6f);
        for(int i=0;i<3;i++) saw.tick(-128);
        assertFalse(saw.exported);
        saw.tick(-128);
        assertTrue(saw.exported);
        assertEquals(2,saw.products.getFirst().count());
        assertEquals("minecraft:bone_meal",saw.products.getLast().item());
    }

    @Test
    void zeroTickSectionMoveIsImmediate() {
        var t=new PonderPlayback.Transform(30,0,new Vector3f(0,-3,0),new Vector3f(),new Vector3f());
        assertEquals(0,t.progress(29));
        assertEquals(1,t.progress(30));
    }

    @Test
    void factoryRouteModesReachTheSourceWithNoBacktracking() {
        for(int x=-6;x<=6;x++) for(int z=-6;z<=6;z++) for(int mode=0;mode<5;mode++) {
            var path=PonderPanels.candidate(x,z,mode);
            assertEquals(-x,path.stream().mapToInt(Direction::getStepX).sum());
            assertEquals(-z,path.stream().mapToInt(Direction::getStepZ).sum());
            assertEquals(Math.abs(x)+Math.abs(z),path.size());
        }
    }
}
