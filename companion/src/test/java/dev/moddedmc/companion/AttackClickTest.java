package dev.moddedmc.companion;

import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class AttackClickTest {
    @Test
    void acceptsOnlyTargetedPressedBindingsForLogicalItems() {
        String key = "moddedmc:attack_click/example:spear";
        assertEquals(new PlayerActions.AttackClick(Identifier.parse("example:spear")),
                PlayerActions.AttackClick.parse(key, true, 1));
        assertNull(PlayerActions.AttackClick.parse(key, false, 1));
        assertNull(PlayerActions.AttackClick.parse(key, true, 2));
        assertNull(PlayerActions.AttackClick.parse("moddedmc:attack_click/minecraft:stick", true, 1));
        assertNull(PlayerActions.AttackClick.parse("moddedmc:attack_click/", true, 1));
    }

    @Test
    void passengerAttackUsesItsOwnUntargetedPressedBinding() {
        String key = "moddedmc:item_attack/alexsmobs:falconry_glove/minecraft:cat";
        assertEquals(new PlayerActions.ItemAttack(Identifier.parse("alexsmobs:falconry_glove"),
                Identifier.parse("minecraft:cat")), PlayerActions.ItemAttack.parse(key, false, 1));
        assertNull(PlayerActions.ItemAttack.parse(key, true, 1));
        assertNull(PlayerActions.ItemAttack.parse(key, false, 2));
        assertNull(PlayerActions.ItemAttack.parse("moddedmc:attack_click/example:spear", false, 1));
        assertNull(PlayerActions.AttackClick.parse(key, true, 1));
    }
}
