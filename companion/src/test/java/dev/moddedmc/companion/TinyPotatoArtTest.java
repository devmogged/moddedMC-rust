package dev.moddedmc.companion;

import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;
import java.util.Set;
import static org.junit.jupiter.api.Assertions.*;

class TinyPotatoArtTest {
    @Test
    void namedItemsSelectReleaseModelsAndStripRunePrefixes() {
        var bob = Identifier.parse("quark:moddedmc/parts/tiny_potato/bob");
        var normal = Identifier.parse("quark:moddedmc/parts/tiny_potato/fallback/default");
        var angry = Identifier.parse("quark:moddedmc/parts/tiny_potato/fallback/angry");
        var models = Set.of(bob, normal, angry);
        var name = TinyPotatoArt.parse(" §aShiny Blank Bob ");
        assertTrue(name.enchanted());
        assertEquals("blank", name.rune());
        assertEquals("light_gray", TinyPotatoArt.parse("Glowy Light Grey Bob").rune());
        assertEquals("rainbow", TinyPotatoArt.parse("Shiny LGBTQ+ Bob").rune());
        assertEquals("rainbow", TinyPotatoArt.parse("Shiny Gay Homosexual Bob").rune());
        assertNull(TinyPotatoArt.parse("Blue Bob").rune());
        assertNull(TinyPotatoArt.parse("Shiny Bob").rune());
        assertEquals(bob, TinyPotatoArt.model(name, true, models::contains));
        assertEquals(bob, TinyPotatoArt.model(TinyPotatoArt.parse("Glowy Light Grey Bob"), false, models::contains));
        assertEquals(normal, TinyPotatoArt.model(TinyPotatoArt.parse("Blank Bob"), false, models::contains));
        assertEquals(angry, TinyPotatoArt.model(TinyPotatoArt.parse("Unknown"), true, models::contains));
        assertEquals(normal, TinyPotatoArt.model(TinyPotatoArt.parse("fallback/angry"), false, models::contains));
        assertNull(TinyPotatoArt.model(name, false, model -> false));
    }

    @Test
    void literalSectionSignsDoNotBecomeFormattingCodes() {
        assertEquals("bob", TinyPotatoArt.parse("§AShiny Blank §rBob").model());
        assertEquals("_xbob", TinyPotatoArt.parse("§xBob").model());
        assertEquals("bob_", TinyPotatoArt.parse("Bob§").model());
        assertFalse(TinyPotatoArt.parse("§xShiny Bob").enchanted());
    }
}
