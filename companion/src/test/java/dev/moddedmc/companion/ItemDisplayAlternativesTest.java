package dev.moddedmc.companion;

import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.FloatTag;
import net.minecraft.nbt.ListTag;
import net.minecraft.world.item.ItemDisplayContext;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class ItemDisplayAlternativesTest {
    private static ListTag floats(float... values) {
        var list = new ListTag();
        for (float value : values) list.add(FloatTag.valueOf(value));
        return list;
    }

    private static CompoundTag valid() {
        var tag = new CompoundTag();
        tag.putString("preference", "create_central_kitchen:render_deployer_using_item_with_custom_transform");
        tag.put("translation", floats(0, 0, -0.125f));
        tag.put("left_rotation", floats(-0.70710677f, 0, 0, 0.70710677f));
        tag.putFloat("scale", 0.5f);
        tag.putByte("context", (byte) 8);
        return tag;
    }

    @Test
    void decodesTheHostContract() {
        var pose = ItemDisplayAlternatives.parse(valid());
        assertNotNull(pose);
        assertEquals("create_central_kitchen", pose.namespace());
        assertEquals(-0.125f, pose.offset().z);
        assertEquals(0.5f, pose.scale());
        assertEquals(ItemDisplayContext.FIXED, pose.context());
        assertEquals(-0.70710677f, pose.rotation().x);
    }

    @Test
    void rejectsMalformedOrUnboundedMetadata() {
        var tag = valid();
        tag.putString("preference", "../escape:pose");
        assertNull(ItemDisplayAlternatives.parse(tag));
        tag = valid();
        tag.put("translation", floats(0, 0, Float.NaN));
        assertNull(ItemDisplayAlternatives.parse(tag));
        tag = valid();
        tag.put("translation", floats(0, 0, 17));
        assertNull(ItemDisplayAlternatives.parse(tag));
        tag = valid();
        tag.put("left_rotation", floats(0, 0, 0, 0));
        assertNull(ItemDisplayAlternatives.parse(tag));
        tag = valid();
        tag.putFloat("scale", Float.POSITIVE_INFINITY);
        assertNull(ItemDisplayAlternatives.parse(tag));
        tag = valid();
        tag.putByte("context", (byte) 10);
        assertNull(ItemDisplayAlternatives.parse(tag));
        tag = valid();
        tag.remove("context");
        assertNull(ItemDisplayAlternatives.parse(tag));
    }
}
