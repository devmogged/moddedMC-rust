package dev.moddedmc.testkit.reference;

import java.util.function.BiFunction;
import net.minecraft.client.Minecraft;
import net.minecraft.core.BlockPos;

/** Compiled only for the Legendary Monsters oracle. */
final class ReferenceProfile {
    static final String ID = "legendary_monsters";
    static final String NAME = "Legendary Monsters";
    // Release 2.2.4 reports the game version in neoforge.mods.toml. The launcher pins its full digest.
    static final String VERSION = "1.21.1";
    static final BiFunction<Minecraft, BlockPos, KineticSample> KINETICS = null;
}
