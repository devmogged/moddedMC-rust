package dev.moddedmc.companion;

import io.netty.buffer.Unpooled;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class RecipeKeysTest {
    @AfterEach void clear() { RecipeKeys.clear(); }

    private static RecipeKeys.Page decode(byte... bytes) {
        var buf = new FriendlyByteBuf(Unpooled.wrappedBuffer(bytes));
        try {
            return RecipeKeys.Page.decode(buf);
        } finally {
            buf.release();
        }
    }

    @Test void pagesAndRefreshesNeverExposePartialOrStaleKeys() {
        RecipeKeys.beginRequest();
        RecipeKeys.receive(decode(new byte[]{1, 1, 0, 0, 0, 42, 0, 3, 'a', ':', 'b', 0, 0}));
        assertNull(RecipeKeys.current());
        var last = decode(new byte[]{1, 2, 0, 0, 0, 44, 0, 3, 'a', ':', 'c'});
        RecipeKeys.receive(last);
        var keys = RecipeKeys.current();
        assertEquals(Identifier.parse("a:b"), keys.get(42));
        assertNull(keys.get(43));
        assertEquals(Identifier.parse("a:c"), keys.get(44));
        RecipeKeys.beginRequest();
        assertNull(RecipeKeys.current());
        RecipeKeys.receive(decode(new byte[]{1, 4}));
        assertSame(keys, RecipeKeys.current());

        RecipeKeys.beginRequest();
        RecipeKeys.receive(decode(new byte[]{1, 1, 0, 0, 0, 42, 0, 0}));
        RecipeKeys.receive(last);
        assertNull(RecipeKeys.current());
    }

    @Test void unavailableIndexClearsStaleEntriesAndAllowsReload() {
        var data = decode(new byte[]{1, 3, 0, 0, 0, 42, 0, 3, 'a', ':', 'b'});
        RecipeKeys.beginRequest();
        RecipeKeys.receive(data);
        RecipeKeys.beginRequest();
        RecipeKeys.receive(decode(new byte[]{1, 3, 0, 0, 0, 0}));
        assertNull(RecipeKeys.current().get(42));
        RecipeKeys.beginRequest();
        RecipeKeys.receive(data);
        assertEquals(Identifier.parse("a:b"), RecipeKeys.current().get(42));
    }

    @Test void oversizedAndTruncatedKeysFailBeforeAllocating() {
        assertThrows(IllegalArgumentException.class, () -> decode(new byte[]{1, 3, 0, 0, 0, 0, 2, 1}));
        assertThrows(IllegalArgumentException.class, () -> decode(new byte[]{1, 3, 0, 0, 0, 0, 0, 3, 'x'}));
        assertThrows(IllegalArgumentException.class, () -> decode(new byte[]{1, 3, -1, -1, -1, -1}));
    }
}
