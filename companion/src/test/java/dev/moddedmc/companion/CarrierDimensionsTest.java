package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.util.UUID;
import net.minecraft.world.entity.EntityAttachments;
import net.minecraft.world.entity.EntityDimensions;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class CarrierDimensionsTest {
    private static final UUID UUID_ON_WIRE = UUID.fromString("12345678-1234-4321-9876-123456789abc");

    private static byte[] packet(int version, int id, float width, float height, float eyes) {
        return ByteBuffer.allocate(33).put((byte) version).putInt(id)
                .putLong(UUID_ON_WIRE.getMostSignificantBits()).putLong(UUID_ON_WIRE.getLeastSignificantBits())
                .putFloat(width).putFloat(height).putFloat(eyes).array();
    }

    @Test
    void matchesTheNetworkIdAndUuid() {
        var update = CarrierDimensions.decode(packet(1, 42, 3.2f, 4.75f, 4.0375f));
        assertNotNull(update);
        assertTrue(update.matches(42, UUID_ON_WIRE));
        assertFalse(update.matches(43, UUID_ON_WIRE));
        assertFalse(update.matches(42, new UUID(0, 0)));
    }

    @Test
    void appliesSaintsDragons088AdultAndJuvenileAtroxiiaBoxes() {
        // ModEntities registers 3.2 by 4.75. DragonEntity applies vanilla's half-size
        // juvenile dimensions before Atroxiia's 0.30 baby hitbox multiplier.
        assertBox(3.2f, 4.75f, 4.0375f);
        assertBox(3.2f * 0.5f * 0.30f, 4.75f * 0.5f * 0.30f, 4.0375f * 0.5f * 0.30f);
    }

    private static void assertBox(float width, float height, float eyes) {
        var update = CarrierDimensions.decode(packet(1, 42, width, height, eyes));
        assertNotNull(update);
        var carrier = new EntityDimensions(1.95f, 2.2f, 1.5f, EntityAttachments.createDefault(1.95f, 2.2f), false);
        var dimensions = update.size().applyTo(carrier);
        var box = dimensions.makeBoundingBox(8.0, 16.0, -2.0);
        assertEquals(width, box.getXsize(), 1e-6);
        assertEquals(width, box.getZsize(), 1e-6);
        assertEquals(height, box.getYsize(), 1e-6);
        assertEquals(16.0, box.minY);
        assertEquals(eyes, dimensions.eyeHeight());
        assertSame(carrier.attachments(), dimensions.attachments());
    }

    @Test
    void growthMakesTheSameCarrierPickableOutsideItsJuvenileBox() {
        var juvenile = CarrierDimensions.decode(packet(1, 42, 0.48f, 0.7125f, 0.605625f));
        var grown = CarrierDimensions.decode(packet(1, 42, 3.2f, 4.75f, 4.0375f));
        assertNotNull(juvenile);
        assertNotNull(grown);
        assertTrue(grown.matches(juvenile.entity(), juvenile.uuid()));

        var carrier = new EntityDimensions(1.95f, 2.2f, 1.5f, EntityAttachments.createDefault(1.95f, 2.2f), false);
        var juvenileDimensions = juvenile.size().applyTo(carrier);
        var juvenileBox = juvenileDimensions.makeBoundingBox(8.0, 16.0, -2.0);
        var grownBox = grown.size().applyTo(juvenileDimensions).makeBoundingBox(8.0, 16.0, -2.0);

        var start = new Vec3(9.25, 16.5, -5.0);
        var end = new Vec3(9.25, 16.5, -1.0);
        assertTrue(juvenileBox.clip(start, end).isEmpty());
        assertTrue(grownBox.clip(start, end).isPresent());
    }

    @Test
    void rejectsUnknownVersionsAndInvalidSizes() {
        assertNull(CarrierDimensions.decode(new byte[32]));
        assertNull(CarrierDimensions.decode(new byte[34]));
        assertNull(CarrierDimensions.decode(packet(2, 42, 1, 2, 1)));
        assertNull(CarrierDimensions.decode(packet(1, -1, 1, 2, 1)));
        assertNull(CarrierDimensions.decode(packet(1, 42, 0, 2, 1)));
        assertNull(CarrierDimensions.decode(packet(1, 42, 1, Float.POSITIVE_INFINITY, 1)));
        assertNull(CarrierDimensions.decode(packet(1, 42, 1, 2, Float.NaN)));
        assertNull(CarrierDimensions.decode(packet(1, 42, 513, 2, 1)));
    }
}
