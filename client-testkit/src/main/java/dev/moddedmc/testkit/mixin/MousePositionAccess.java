package dev.moddedmc.testkit.mixin;

import net.minecraft.client.MouseHandler;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;

/** Update the isolated client's rendered GUI pointer without moving the desktop mouse. */
@Mixin(MouseHandler.class)
public interface MousePositionAccess {
    @Accessor("xpos") double testkitGetXpos();
    @Accessor("ypos") double testkitGetYpos();
    @Accessor("xpos") void testkitXpos(double x);
    @Accessor("ypos") void testkitYpos(double y);
}
