package dev.moddedmc.companion.rig;

import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.ListTag;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class DisplayGlyphsTest {
    private static CompoundTag glyph() {
        var glyph = new CompoundTag();
        glyph.putString("text", "A");
        glyph.putFloat("x", -.25f);
        glyph.putFloat("y", 0);
        glyph.putFloat("z", 0);
        glyph.putFloat("scale", .05f);
        glyph.putFloat("height", 3);
        glyph.putInt("bright", 0xee9246);
        glyph.putInt("dark", 0xd94927);
        return glyph;
    }

    private static CompoundTag data(CompoundTag glyph) {
        var list = new ListTag();
        list.add(glyph);
        var root = new CompoundTag();
        root.put("moddedmc:display_glyphs", list);
        return root;
    }

    @Test void preservesLocalGeometryAndColors() {
        var glyph = DisplayGlyphs.parse(data(glyph())).getFirst();
        assertEquals("A", glyph.text());
        assertEquals(-.25f, glyph.x());
        assertEquals(.05f, glyph.scale());
        assertEquals(0xee9246, glyph.bright());
        assertEquals(0xd94927, glyph.dark());
        assertEquals(0x808080, DisplayGlyphs.mix(0xffffff, 0, .5f));
    }

    @Test void rejectsNonFiniteAndUnboundedGlyphs() {
        var bad = glyph();
        bad.putFloat("scale", Float.NaN);
        assertTrue(DisplayGlyphs.parse(data(bad)).isEmpty());
        bad = glyph();
        bad.putString("text", "invalid\ntext");
        assertTrue(DisplayGlyphs.parse(data(bad)).isEmpty());
        bad = glyph();
        bad.putInt("bright", -1);
        assertTrue(DisplayGlyphs.parse(data(bad)).isEmpty());
        assertTrue(DisplayGlyphs.parse(new CompoundTag()).isEmpty());
    }
}
