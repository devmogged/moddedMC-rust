package dev.moddedmc.companion;

import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.LivingEntity;

/** Local prediction identifies the same worn items as the native travel rule. */
public final class DivingBoots {
    public static final int COPPER = 1;
    public static final int NETHERITE = 2;
    private static final Identifier COPPER_MODEL = Identifier.parse("create:copper_diving_boots");
    private static final Identifier NETHERITE_MODEL = Identifier.parse("create:netherite_diving_boots");

    private DivingBoots() {}

    public static int tier(LivingEntity actor) {
        var model = actor.getItemBySlot(EquipmentSlot.FEET).get(DataComponents.ITEM_MODEL);
        if (NETHERITE_MODEL.equals(model)) return NETHERITE;
        if (COPPER_MODEL.equals(model)) return COPPER;
        return 0;
    }
}
