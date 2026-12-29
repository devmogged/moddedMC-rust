package dev.moddedmc.companion;

import net.minecraft.nbt.CompoundTag;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class NativeMapCanvasTest {
    private static final String KEY = "moddedmc:map_canvas";
    private static final int PIXELS = 128 * 128;

    private static CompoundTag root(int version, int[] colors, byte[] indices) {
        var tag = new CompoundTag();
        tag.putInt("version", version);
        if (colors != null) tag.putIntArray("palette", colors);
        if (indices != null) tag.putByteArray("indices", indices);
        return tag;
    }

    private static CompoundTag data(CompoundTag root) {
        var tag = new CompoundTag();
        tag.put(KEY, root);
        return tag;
    }

    @Test
    void oneColorAndFullPaletteKeepExactRasterBytes() {
        var one = NativeMapCanvas.readRaster(data(root(1, new int[]{0x80FF0040}, new byte[PIXELS])));
        assertNotNull(one);
        assertArrayEquals(new int[]{0x80FF0040}, one.colors());
        assertArrayEquals(new byte[PIXELS], one.indices());

        var colors = new int[256];
        for (int i = 0; i < colors.length; i++) colors[i] = 0xFF000000 | (i << 16) | i;
        var indices = new byte[PIXELS];
        for (int i = 0; i < indices.length; i++) indices[i] = (byte) (i % 256);
        var tag = root(1, colors, indices);
        tag.putInt("label_color", 0xFF123456);
        var stackData = data(tag);
        var before = stackData.copy();

        var raster = NativeMapCanvas.readRaster(stackData);
        assertNotNull(raster);
        assertArrayEquals(colors, raster.colors());
        assertArrayEquals(indices, raster.indices());
        assertEquals(0xFF123456, raster.root().getIntOr("label_color", 0));
        assertEquals(128, Byte.toUnsignedInt(raster.indices()[128]));
        assertEquals(255, Byte.toUnsignedInt(raster.indices()[PIXELS - 1]));
        assertEquals(before, stackData);
    }

    @Test
    void absentWrongTypeAndUnsupportedVersionDoNotAdmitARaster() {
        assertNull(NativeMapCanvas.readRaster(new CompoundTag()));
        var wrongRoot = new CompoundTag();
        wrongRoot.putInt(KEY, 1);
        assertNull(NativeMapCanvas.readRaster(wrongRoot));

        for (int version : new int[]{0, -1, 2}) {
            assertNull(NativeMapCanvas.readRaster(data(root(version, new int[]{1}, new byte[PIXELS]))));
        }
        var noVersion = root(1, new int[]{1}, new byte[PIXELS]);
        noVersion.remove("version");
        assertNull(NativeMapCanvas.readRaster(data(noVersion)));
        noVersion.putString("version", "1");
        assertNull(NativeMapCanvas.readRaster(data(noVersion)));

        assertNull(NativeMapCanvas.readRaster(data(root(1, null, new byte[PIXELS]))));
        assertNull(NativeMapCanvas.readRaster(data(root(1, new int[]{1}, null))));
        var wrongPalette = root(1, null, new byte[PIXELS]);
        wrongPalette.putByteArray("palette", new byte[]{1});
        assertNull(NativeMapCanvas.readRaster(data(wrongPalette)));
        var wrongIndices = root(1, new int[]{1}, null);
        wrongIndices.putIntArray("indices", new int[PIXELS]);
        assertNull(NativeMapCanvas.readRaster(data(wrongIndices)));
    }

    @Test
    void overflowingNumericVersionMustNotSelectAValidRaster() {
        var tag = root(1, new int[]{1}, new byte[PIXELS]);
        assertNotNull(NativeMapCanvas.readRaster(data(tag)));
        tag.putLong("version", 4_294_967_297L);
        var invalid = data(tag);
        var before = invalid.copy();
        assertNull(NativeMapCanvas.readRaster(invalid));
        assertEquals(before, invalid);
    }

    @Test
    void fractionalNumericVersionMustNotSelectAValidRaster() {
        var tag = root(1, new int[]{1}, new byte[PIXELS]);
        assertNotNull(NativeMapCanvas.readRaster(data(tag)));
        tag.putDouble("version", 1.5);
        var invalid = data(tag);
        var before = invalid.copy();
        assertNull(NativeMapCanvas.readRaster(invalid));
        assertEquals(before, invalid);
    }

    @Test
    void doubleAccessorRetainsExactNumericVersionMeaning() {
        var tag = new CompoundTag();
        assertEquals(0.0, tag.getDoubleOr("version", 0.0));
        tag.putString("version", "1");
        assertEquals(0.0, tag.getDoubleOr("version", 0.0));

        tag.putByte("version", (byte) 1);
        assertEquals(1.0, tag.getDoubleOr("version", 0.0));
        tag.putShort("version", (short) 1);
        assertEquals(1.0, tag.getDoubleOr("version", 0.0));
        tag.putInt("version", 1);
        assertEquals(1.0, tag.getDoubleOr("version", 0.0));
        tag.putLong("version", 1L);
        assertEquals(1.0, tag.getDoubleOr("version", 0.0));
        tag.putFloat("version", 1.0f);
        assertEquals(1.0, tag.getDoubleOr("version", 0.0));
        tag.putDouble("version", 1.0);
        assertEquals(1.0, tag.getDoubleOr("version", 0.0));

        tag.putLong("version", 4_294_967_297L);
        assertEquals(4_294_967_297.0, tag.getDoubleOr("version", 0.0));
        tag.putDouble("version", 1.5);
        assertEquals(1.5, tag.getDoubleOr("version", 0.0));
        tag.putDouble("version", Math.nextUp(1.0));
        assertEquals(Math.nextUp(1.0), tag.getDoubleOr("version", 0.0));
        tag.putDouble("version", Double.NaN);
        assertTrue(Double.isNaN(tag.getDoubleOr("version", 0.0)));
        tag.putDouble("version", Double.POSITIVE_INFINITY);
        assertEquals(Double.POSITIVE_INFINITY, tag.getDoubleOr("version", 0.0));
    }

    @Test
    void mathematicallyExactNumericVersionsStillSelectAValidRaster() {
        var tag = root(1, new int[]{1}, new byte[PIXELS]);
        assertNotNull(NativeMapCanvas.readRaster(data(tag)));
        tag.putByte("version", (byte) 1);
        assertNotNull(NativeMapCanvas.readRaster(data(tag)));
        tag.putShort("version", (short) 1);
        assertNotNull(NativeMapCanvas.readRaster(data(tag)));
        tag.putLong("version", 1L);
        assertNotNull(NativeMapCanvas.readRaster(data(tag)));
        tag.putFloat("version", 1.0f);
        assertNotNull(NativeMapCanvas.readRaster(data(tag)));
        tag.putDouble("version", 1.0);
        assertNotNull(NativeMapCanvas.readRaster(data(tag)));
    }

    @Test
    void nonFiniteAndAdjacentNumericVersionsDoNotSelectAValidRaster() {
        var tag = root(1, new int[]{1}, new byte[PIXELS]);
        for (double version : new double[]{
                Math.nextDown(1.0), Math.nextUp(1.0),
                Double.NaN, Double.NEGATIVE_INFINITY, Double.POSITIVE_INFINITY
        }) {
            tag.putDouble("version", version);
            var invalid = data(tag);
            var before = invalid.copy();
            assertNull(NativeMapCanvas.readRaster(invalid));
            assertEquals(before, invalid);
        }
    }

    private static CompoundTag markerTag() {
        var tag = new CompoundTag();
        tag.putString("dimension", "minecraft:overworld");
        tag.putString("texture", "fixture:textures/marker.png");
        tag.putFloat("blocks_per_pixel", 4.0f);
        tag.putInt("center_x", 0);
        tag.putInt("center_z", 0);
        return tag;
    }

    @Test
    void markerKeepsExactSignedNumericCentersAndExistingDefaults() {
        var tag = markerTag();
        var marker = NativeMapCanvas.marker(tag);
        assertNotNull(marker);
        assertEquals(0, marker.centerX());
        assertEquals(0, marker.centerZ());
        assertEquals(4.0f, marker.scale());
        assertEquals(0.0f, marker.yawOffset());
        assertEquals("minecraft:overworld", marker.dimension().toString());
        assertEquals("fixture:textures/marker.png", marker.texture().toString());

        tag.putByte("center_x", (byte) -17);
        tag.putShort("center_z", (short) 33);
        marker = NativeMapCanvas.marker(tag);
        assertNotNull(marker);
        assertEquals(-17, marker.centerX());
        assertEquals(33, marker.centerZ());

        tag.putInt("center_x", Integer.MIN_VALUE);
        tag.putInt("center_z", Integer.MAX_VALUE);
        marker = NativeMapCanvas.marker(tag);
        assertNotNull(marker);
        assertEquals(Integer.MIN_VALUE, marker.centerX());
        assertEquals(Integer.MAX_VALUE, marker.centerZ());

        tag.putLong("center_x", Integer.MIN_VALUE);
        tag.putDouble("center_z", Integer.MAX_VALUE);
        marker = NativeMapCanvas.marker(tag);
        assertNotNull(marker);
        assertEquals(Integer.MIN_VALUE, marker.centerX());
        assertEquals(Integer.MAX_VALUE, marker.centerZ());

        tag.putFloat("center_x", -1234.0f);
        tag.putDouble("center_z", 3456.0);
        tag.putFloat("yaw_offset", 450.0f);
        var before = tag.copy();
        marker = NativeMapCanvas.marker(tag);
        assertNotNull(marker);
        assertEquals(-1234, marker.centerX());
        assertEquals(3456, marker.centerZ());
        assertEquals(90.0f, marker.yawOffset());
        assertEquals(before, tag);
    }

    @Test
    void absentWrongTypedFractionalOverflowingOrNonFiniteMarkerCentersRefuse() {
        for (String key : new String[]{"center_x", "center_z"}) {
            var tag = markerTag();
            tag.remove(key);
            assertNull(NativeMapCanvas.marker(tag));
            tag.putString(key, "0");
            assertNull(NativeMapCanvas.marker(tag));
            tag.put(key, new CompoundTag());
            assertNull(NativeMapCanvas.marker(tag));
            tag.putByteArray(key, new byte[]{0});
            assertNull(NativeMapCanvas.marker(tag));

            for (long value : new long[]{
                    (long) Integer.MIN_VALUE - 1, (long) Integer.MAX_VALUE + 1,
                    4_294_967_296L, Long.MIN_VALUE, Long.MAX_VALUE
            }) {
                tag.putLong(key, value);
                assertNull(NativeMapCanvas.marker(tag));
            }
            for (double value : new double[]{
                    0.5, -0.5, Math.nextUp(1.0),
                    Math.nextDown((double) Integer.MIN_VALUE),
                    Math.nextUp((double) Integer.MAX_VALUE),
                    Double.NaN, Double.NEGATIVE_INFINITY, Double.POSITIVE_INFINITY
            }) {
                tag.putDouble(key, value);
                var before = tag.copy();
                assertNull(NativeMapCanvas.marker(tag));
                assertEquals(before, tag);
            }
        }
    }

    @Test
    void paletteAndPixelCountsMustMatchExistingBounds() {
        for (int count : new int[]{0, 257}) {
            assertNull(NativeMapCanvas.readRaster(data(root(1, new int[count], new byte[PIXELS]))));
        }
        for (int length : new int[]{0, PIXELS - 1, PIXELS + 1}) {
            assertNull(NativeMapCanvas.readRaster(data(root(1, new int[]{1}, new byte[length]))));
        }
    }

    @Test
    void everyIndexIncludingLastIsUnsignedAndInsideDeclaredPalette() {
        // These would pass if indices were compared as signed bytes, or if
        // admission stopped before the final pixel.
        for (int count : new int[]{1, 127, 128, 255}) {
            var indices = new byte[PIXELS];
            indices[PIXELS - 1] = (byte) count;
            var invalid = data(root(1, new int[count], indices));
            var before = invalid.copy();
            assertNull(NativeMapCanvas.readRaster(invalid));
            assertEquals(before, invalid);

            indices[PIXELS - 1] = (byte) (count - 1);
            var valid = NativeMapCanvas.readRaster(data(root(1, new int[count], indices)));
            assertNotNull(valid);
            assertEquals(count - 1, Byte.toUnsignedInt(valid.indices()[PIXELS - 1]));
        }
    }
}
