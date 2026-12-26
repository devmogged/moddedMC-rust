package dev.moddedmc.companion;

import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.util.Arrays;
import java.util.HexFormat;
import java.util.List;
import net.minecraft.ChatFormatting;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtIo;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.contents.TranslatableContents;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class ConditionalItemTooltipsTest {
    private static final String DATA = "moddedmc:data";

    private static CompoundTag bound(int x) {
        var fields = new CompoundTag();
        fields.putInt("Version", 1);
        fields.putString("Dimension", "minecraft:overworld");
        fields.putInt("X", x);
        fields.putInt("Y", 150);
        fields.putInt("Z", 0);
        return fields;
    }

    private static CompoundTag pack(CompoundTag fields) throws IOException {
        var bytes = new ByteArrayOutputStream();
        try (var out = new DataOutputStream(bytes)) {
            NbtIo.write(fields, out);
        }
        var tag = new CompoundTag();
        tag.putByteArray(DATA, bytes.toByteArray());
        return tag;
    }

    // Six actual legacy remote payloads from the retained marked stock test actor.
    private static CompoundTag retained(int marker) {
        String hex = switch (marker) {
            case 601 -> "0a000008000944696d656e73696f6e00136d696e6563726166743a6f766572776f726c6403000756657273696f6e000000010300015a000000000300015900000096030001580000000400";
            case 602 -> "0a000008000944696d656e73696f6e00136d696e6563726166743a6f766572776f726c64030001590000009603000756657273696f6e000000010300015a00000000030001580000000000";
            case 603 -> "0a00000300015a000000000300015900000096010007456e61626c656400030001580000000003000756657273696f6e0000000108000944696d656e73696f6e00136d696e6563726166743a6f766572776f726c6400";
            case 604 -> "0a00000300015a0000000003000756657273696f6e00000001030001590000009608000944696d656e73696f6e00136d696e6563726166743a6f766572776f726c64030001580000000000";
            case 605 -> "0a0000030001590000009608000944696d656e73696f6e00136d696e6563726166743a6f766572776f726c6403000756657273696f6e0000000103000158000000000300015a0000000000";
            case 606 -> "0a00000300015a0000000008000944696d656e73696f6e00136d696e6563726166743a6f766572776f726c64030001580000000003000756657273696f6e00000001030001590000009600";
            default -> throw new IllegalArgumentException("unknown retained test marker");
        };
        var tag = new CompoundTag();
        tag.putByteArray(DATA, HexFormat.of().parseHex(hex));
        return tag;
    }

    @Test
    void allSixSavedRemoteDefinitionsUseTheStoredBindingAndSelection() throws IOException {
        var inventory = retained(601);
        var copy = inventory.copy();
        var inv = ConditionalItemTooltips.remoteDefinition("inventory_remote", inventory);
        assertEquals(List.of("Use on a Storage Network Root to link this remote.",
                "[4, 150, 0, minecraft:overworld]"), inv.stream().map(Component::getString).toList());
        assertEquals(0xaaaaaa, inv.getFirst().getStyle().getColor().getValue());
        assertEquals(0x555555, inv.get(1).getStyle().getColor().getValue());
        assertEquals(copy, inventory);

        var builder = retained(602);
        var selection = new CompoundTag();
        selection.putString("Name", "minecraft:oak_planks");
        builder.put("blockstate", selection);
        var build = ConditionalItemTooltips.remoteDefinition("builder_remote", builder);
        assertEquals(3, build.size());
        var chosen = build.get(2);
        assertEquals(0x55ffff, chosen.getStyle().getColor().getValue());
        assertEquals("block.minecraft.oak_planks",
                assertInstanceOf(TranslatableContents.class, chosen.getSiblings().getFirst().getContents()).getKey());

        var collect = ConditionalItemTooltips.remoteDefinition("collector_remote", retained(603));
        assertEquals("Collecting: Off", collect.get(2).getString());
        assertEquals("Collecting: On",
                ConditionalItemTooltips.remoteDefinition("collector_remote", pack(bound(0))).get(2).getString());
        var paths = List.of("crafting_remote", "expanded_remote", "picker_remote");
        var hints = List.of("Use on a Storage Network Root to link this remote.",
                "Large inventory view. Use a low GUI scale if it does not fit.",
                "Use on a block to request matching items.");
        for (int i = 0; i < paths.size(); i++) {
            var rows = ConditionalItemTooltips.remoteDefinition(paths.get(i), retained(604 + i));
            assertEquals(List.of(hints.get(i), "[0, 150, 0, minecraft:overworld]"),
                    rows.stream().map(Component::getString).toList());
        }
        assertNull(ConditionalItemTooltips.remoteDefinition("not_a_remote", inventory));
    }

    @Test
    void malformedAndWrongTypedSavedFieldsCannotCreateAnAddress() throws IOException {
        var wrong = bound(4);
        wrong.putByte("X", (byte)4);
        assertEquals(1, ConditionalItemTooltips.remoteDefinition("inventory_remote", pack(wrong)).size());
        wrong = bound(4);
        wrong.putByte("Version", (byte)1);
        assertEquals(1, ConditionalItemTooltips.remoteDefinition("inventory_remote", pack(wrong)).size());
        var tag = pack(bound(4));
        var bytes = tag.getByteArray(DATA).orElseThrow();
        tag.putByteArray(DATA, Arrays.copyOf(bytes, bytes.length + 1));
        assertNull(ConditionalItemTooltips.remoteDefinition("inventory_remote", tag));
        tag.putByteArray(DATA, new byte[16_385]);
        assertNull(ConditionalItemTooltips.remoteDefinition("inventory_remote", tag));
        tag.putString(DATA, "not NBT");
        assertNull(ConditionalItemTooltips.remoteDefinition("inventory_remote", tag));
    }

    @Test
    void missingRowsAreInsertedWithoutChangingCustomLoreOrDuplicatingNativeRows() throws IOException {
        var rows = ConditionalItemTooltips.remoteDefinition("inventory_remote", retained(601));
        Component title = Component.literal("Storage Remote");
        Component custom = Component.literal("Keepsake").withStyle(ChatFormatting.ITALIC);
        var original = List.of(title, custom);
        assertEquals(List.of(title, rows.get(0), rows.get(1), custom),
                ConditionalItemTooltips.mergeRemoteRows(original, List.of(custom), List.of(custom), rows));
        assertEquals(List.of(title, custom), original);

        var partial = List.of(title, rows.get(0), custom);
        assertEquals(List.of(title, rows.get(0), rows.get(1), custom),
                ConditionalItemTooltips.mergeRemoteRows(partial,
                        List.of(rows.get(0), custom), List.of(rows.get(0), custom), rows));
        var full = List.of(title, rows.get(0), rows.get(1), custom);
        assertNull(ConditionalItemTooltips.mergeRemoteRows(full, List.of(rows.get(0), rows.get(1), custom),
                List.of(rows.get(0), rows.get(1), custom), rows));
        assertNull(ConditionalItemTooltips.mergeRemoteRows(List.of(title), List.of(custom), List.of(custom), rows));
    }
}
